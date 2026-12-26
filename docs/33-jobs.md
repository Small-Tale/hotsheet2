# 33 — Jobs

**Status: Partial.** The core model, state machine and local store ship in
`crates/hotsheet-jobs` (HS2-GCHX8V, §33.7), with the CLI monitor
(HS2-5TC1GQ, §33.8) and file watchers (HS2-N1QDZW, §33.10). CI watches ship
for GitHub Actions, GitLab, Buildkite, CircleCI, Jenkins, Azure Pipelines
and Bitbucket Pipelines (HS2-3R9V0R, HS2-TPAHYA, HS2-17HVNP, HS2-7H0S8R,
HS2-JZ1DD2, HS2-BWF72S, §33.9–§33.11d). Validation and deployment runners
are shipped (HS2-BWAPSX, §33.12).

Headless reporting and capability-aware retry (HS2-V4Q2MA, HS2-TF6AZT, §33.13),
authenticated REST and change-stream invalidations (HS2-WPFWS8, §33.14), and
MCP reporting and inspection (HS2-B2PAVJ, §33.15) ship alongside the web Job
surfaces (HS2-JR20NM, HS2-4VK4BN, HS2-3Y8HQF, §33.5) and test-runner kinds
(HS2-YD292M, §33.16). Ticket result summaries ship for Markdown/Git sources
(HS2-BDH12X) and for GitHub Issues, Jira, GitLab and installed ticket sources
(HS2-GM3FJJ, §33.17). Configured programs ship as owned Jobs with failure-only
notifications (HS2-YT619Z, HS2-FCBYC8, §33.18); shell/AI launches keep their small
history.
See §33.6 for implementation boundaries.

A **Job** is a transient, machine-local record of long-running work such as a test
run, a project command, or a wait for CI. It is not a ticket: it has no provider,
priority, Up Next position, status workflow, or ticket sync. Its vocabulary is
**steps** for sub-progress, **feed** for streamed detail, and **outcome** for the
result. A Job may link to the qualified `(connection_id, native_id)` of the ticket
that spawned it. Completion writes a short result summary to that ticket through
its authoritative provider; the Job and its feed stay local.

## 33.1 Identity and record

Each Job has a ULID, checkout id, producer kind and stable job key, title, creation
and update times, status, optional outcome summary, producer lease identity, and
optional spawning-ticket link. The job key groups comparable runs for historical
ETA; it is not the Job id. A title describes the work without copying private
feed content. A producer may publish a URL only when its kind declares `open_url`.

The status is one of `queued`, `running`, `waiting`, `succeeded`, `failed`,
`cancelled`, or `lost`. `waiting` means an active producer is waiting on an
external condition, such as a queued CI run. `lost` means the producer stopped
reporting without an outcome. A lease is renewed by the producer; the CLI and
server can detect expiry after a restart. For an owned process, liveness is tied
to the process-journal launch id, never a bare PID.

Each Job has a dynamic tree of steps. Every step has a stable id within the Job,
label, status, optional `done` and `total` with a unit, positive weight, and
children. Producers may add steps as the plan becomes known. A parent rolls up
its children's weighted fractions; an active child without a total makes the
rollup partly indeterminate. A failed or cancelled step retains its last measured
fraction rather than displaying 100%. A finished Job keeps no open step (HS2-SHB5Q0):
every terminal transition closes, at every depth, a `pending` step as `skipped` and
an `active` one in the Job's final form. That form is `succeeded`, `failed`, or
`cancelled`; a cancelled or lost Job gives `cancelled`. Its `done` and `total` are
kept. The store closes the tree, so a producer's outcome, a monitor's confirmed
cancel or stop watching, a queued cancel and lease loss all agree, and every reader
sees the same final tree: inspector, `job show`, MCP and result notes. Invalid totals, duplicate ids, or cycles
are rejected. ETA is producer-supplied when available; otherwise it is estimated
from completed Jobs with the same job key. An insufficient history gives no ETA.

The feed is a bounded sequence of entries with monotonically increasing `seq`
values and a cursor for replay. A reader gets entries after its cursor, or an
explicit gap when retention has removed them, then resumes from the current
cursor. The producer may also report a few latest-value fields, such as the
current test or CI step. Feed data can contain local output: it is never copied
to ticket notes, notifications, telemetry, or the synced ticket store.

## 33.2 State machine

The core crate tests the following transitions and rejects every unlisted one.
Updates within the same nonterminal state may change steps, feed, ETA, and lease
without creating a status transition. A final outcome is immutable; retry makes
a new Job linked to the old one.

| From                 | To                    | Required event and rule                                                                                                                                   |
| -------------------- | --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| New                  | `queued`              | Create a valid Job with a checkout and producer kind.                                                                                                     |
| `queued`             | `running`             | The producer starts work and takes a live lease.                                                                                                          |
| `queued`             | `waiting`             | A watch producer begins observing an external condition.                                                                                                  |
| `queued`             | `cancelled`           | A supported cancellation is acknowledged before work starts.                                                                                              |
| `running`            | `waiting`             | The producer reports a live external wait.                                                                                                                |
| `waiting`            | `running`             | The producer reports that work resumed.                                                                                                                   |
| `running`, `waiting` | `succeeded`, `failed` | The producer reports an outcome.                                                                                                                          |
| `running`, `waiting` | `cancelled`           | The owning process or supported external operation confirms cancellation. A request alone does not finish the Job.                                        |
| `running`, `waiting` | `lost`                | The lease expires and recovery cannot confirm a live owner.                                                                                               |
| `lost`               | `running`, `waiting`  | A watch producer reattaches to the same external operation with verified identity and a fresh lease. An owned or reported Job cannot use this transition. |

An unsupported cancel action is absent, not a transition. A cancel request that
fails leaves the Job in its prior state and reports the failure. Terminal states
`succeeded`, `failed`, and `cancelled` cannot resume. `lost` is terminal for owned
and reported producers; a user retry creates a new Job. The core transition tests
cover valid edges, every invalid edge, repeated and out-of-order reports, lease
expiry versus late outcomes, cancellation races, and watch reattachment. A late
message from an earlier lease cannot overwrite a newer generation or outcome.

## 33.3 Local storage, recovery, and retention

The CLI writes Jobs under `${HOTSHEET_HOME}/jobs/<checkout-component>/<ulid>/` without a
server. A Job directory contains an atomically replaced snapshot and a bounded
append-only feed with enough cursor information to detect gaps after compaction.
The directory is machine-local, outside the ticket store and source checkout; it
is never synced. Concurrent CLI, monitor, and server access must preserve one
ordered state machine and monotonic feed sequence. Readers reject an unknown
record version rather than rewriting it.

After a restart, the CLI or server reloads the snapshot and reconciles the
producer lease and launch identity. An owned Job whose process is gone becomes
`lost`; a watch Job can reattach to its external operation. A lightweight
monitor may run without a server and report through the same CLI/store path.
Finished Jobs remain for a short, bounded recovery window, then disappear.
Retention caps the Job count per checkout and feed bytes per Job; dismissal may remove a
finished Job sooner. The durable trace is only the result summary on its
spawning ticket, when one exists. Summary writes are idempotent by Job id and
contain outcome and identifiers, not feed lines (§33.17).

## 33.4 Producers and capabilities

One Job core supports three producer families, each with specialization plugins:

| Family        | Source of truth                                      | Examples                                                  | Cancellation                                                                             |
| ------------- | ---------------------------------------------------- | --------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| Owned process | Hot Sheet's child-process launch and process journal | Project commands; `check.sh`, nextest, vitest, Playwright | Stop the owned process group and confirm exit.                                           |
| Watch         | An external operation                                | GitHub Actions CI, later other CI systems                 | Provider cancel only when supported; otherwise stop watching is a distinct local action. |
| Reported      | An outside producer reporting through CLI or MCP     | Agent or script progress                                  | Only when it registers a verifiable launch id or cancel hook.                            |

The kind's manifest declares its family, parser, job key, and capabilities:
`cancel`, `retry`, and `open_url` when supported. A client exposes only declared
actions. A watch monitor may poll its external source with bounded backoff while
the Job is active; many clients must not each poll. Clients receive changes from
the hosting server's existing change stream with cursor replay and bounded
reconnect backoff. No server is needed to create, update, read, or monitor Jobs
through the CLI. A monitor that polls CI remains lightweight and can be started
for that Job alone (HS2-5TC1GQ).

## 33.5 Surfaces and access

Jobs appear at the top of List View and the top of the **Started** column in
Column View, separate from ticket rows. The ticket details header links to a
Job it spawned. Workers view has a **System** column for each connected system,
showing that system's Jobs. A compact summary shows title, status, progress, and
ETA; the status, progress and ETA text reads on its own line below the title so a
narrow card keeps the title readable (HS2-HN4TZJ). Expansion shows the step tree and the bounded feed behind a counted
Output disclosure. The feed is collapsed by default. These surfaces do not make a Job draggable or editable as a ticket.

The metadata line on Started and Workers Job cards shows the relative time since
the displayed Job started (HS2-WXRQCX). A merged card shows its lead Job's start.
Cards with no recorded start omit the label. An on-page clock advances the label
without rereading Jobs.

The headless CLI can list, inspect, tail, cancel, retry, and dismiss Jobs and
start owned, watch, and reported work. MCP provides equivalent observation and
reporting for agents. The server reads the same local store, serves authorized
REST and change-stream views, and mediates remote actions. A remote client sees
Jobs only through the server that owns the checkout; it cannot sync the records
to its own machine. Cancel and feed access honor that server's session role and
revocation rules. Feed content is never included in notification payloads.

### List and Started-column client (HS2-JR20NM)

The List and Started-column summaries share one Job component outside the ticket
listboxes. Ticket counts, selection, dragging and pagination still count only
tickets; Jobs and Started tickets use one column scroller.

**Selecting a Job (HS2-XNTFMT).** A Job row is selectable like a ticket row,
reversing HS2-JR20NM's static group. Its rows are options in their own
single-select "Jobs" listbox. A click, Enter or Space selects one, and the
selection is marked as a ticket's is. The details open in the right rail's **Job
Inspector**, never inline, and the row has no expand chevron. On a phone the
inspector is pushed as a page with Back, as a selected ticket's is. The inspector
toolbar holds Cancel, Stop Watching (eye-off, on every unfinished watch Job, whether
or not it can be cancelled; HS2-R31A38), Open (the run link) and Dismiss. On a merged
row, Stop Watching stops each Job the row stands for. Its content is the title,
the state line with any merged count, the step bars, the fields, the "Also covers"
line for merged CI commits, and Output. Tickets and Jobs share one selection:
selecting a Job clears the ticket (and unreadable-ticket) selection and any other
project's Job, and selecting a ticket clears the Job. A Cmd, Ctrl or Shift click on
a Job selects only that Job, since Jobs join no multi-selection or batch action.
Escape does not clear a Job selection, as it does not clear a ticket's. A selected
Job that a refresh no longer lists (dismissed, pruned or retained away) leaves the
selection, as a ticket that leaves the view does. The inspector then returns to
its placeholder. A selected merged CI row stays selected while its members change,
and the inspector shows the row's current lead.

A ticket's own inspector and reader list its linked Jobs (HS2-4VK4BN) as static
rows that expand in place with the same details. Selecting one there would replace
the ticket being read, so those rows keep their chevron.

A Job's details show its hierarchical step labels and, when the Job has written
output, a collapsed **Output** disclosure counting the lines written (`feed.next_seq − 1`,
from the Job view, without a feed read). Opening it shows the latest 100 feed
entries as plain text; a missing earlier range is identified. Only an open Output
of a selected or expanded Job fetches its feed, and stream refreshes reread only open ones.
A Job that has never written output shows no Output section, rather than an empty
or disabled one (HS2-JYXWZ1): owned processes write their stdout and stderr lines
and reported Jobs their `feed` reports, while CI watches never write a feed, so
they never show Output.
Producer latest-values appear under humanized labels ("Passed: 12", "Watch:
retrying"), never raw keys. A watch whose polls are failing shows one line,
"Provider: unreachable since <date and time> (<reason>)", in place of the retry
state and the two outage values below (HS2-SG75V9). A CI watch's run identity (`current_step`,
`run_attempt`, `run_head_sha`, `run_id`, `run_status`) is left out of the details
because it repeats the status, the active step bar and the run link; `job show`
and MCP keep it (HS2-1ZVWK0).

**One row per CI run (HS2-0NYXW7).** Per-commit CI watches that follow the same
run show as one Job in List, Started and Workers: watch Jobs with the same job key
(provider, repository, branch and workflow), `run_id`, `run_attempt`, status and
liveness form a group. The newest member leads: its title, then a quiet "+N"
badge outside the truncating title, placed inline directly after the title text
so the row's trailing edge stays free; a long title truncates and the badge stays
whole after it (HS2-G7YHVY). Every member's title is in the accessible name
and tooltip. The lead's steps, progress, ETA, run link and details stand for the
group. Dismiss on a finished group dismisses every member; Cancel goes to the
lead, since cancelling the shared run is one provider request. Each commit keeps
its own Job record, so gates, `job show`, MCP and ticket Job indicators stay per
commit. A member that stops watching, finishes differently, or that a newer run
covers alone splits out on the next snapshot. GitHub watches awaiting a run group
by repository, branch, workflow and liveness and display "Awaiting CI"
(HS2-Z6R8JT). Their per-commit gates stay pending. Other unmatched Jobs remain
separate.
Cancel appears only for a declared capability on an active Job, Open only for a
declared HTTP(S) URL, and Dismiss only after the server reports a terminal state.
A rejected action uses the shared toast without inventing a successful transition;
a persistent cancellation failure recorded by the server remains in the Job details.

Each browser project identity owns a resource using its hosting API and native
checkout identity. Pages and change events name the native checkout; request
paths name the browser project, so a remote tab's bridge translates the id and
refuses any other (HS2-DYQ20F). A failed Jobs read shows the warning banner
"Jobs could not be loaded." / "Hot Sheet could not read this project's Jobs."
with Retry, never the raw server message; Jobs already shown stay beside it.
`jobs_changed` invalidations and stream resync reread snapshots;
bursts coalesce, old cursors are ignored, and a changed epoch resets feed state.
Closing a project discards pending replies. There is no network polling. A local
render clock updates ETA text using the server clock estimate; liveness and
retention remain hosting-store decisions. Unknown progress animates only while
the producer is live, so queued, stalled and terminal Jobs cannot imply live work.

**Estimated progress (HS2-GS868H).** A live `running` or `waiting` Job with an
ETA shows an estimate when it is ahead of measured progress: elapsed time from
the Job's start (else its creation) over the span to the ETA, so it agrees with
the time remaining beside it. The client render clock computes it, because the
server writes snapshots only on change and an estimate there would freeze
between producer updates; CLI and MCP keep measured progress and the ETA. The
estimate reads "~40%" and its accessible value "estimated 40%", never as
measured; the shown value is the larger of measured and estimated, so it never
moves backwards as steps finish, and the estimate stops at 95% until an outcome
arrives. Queued, stalled, idle and finished Jobs, and Jobs without an ETA, get no
estimate, so a queued run with no start keeps its plain status. It applies to
every producer family and to the ticket header's Job link; the compact ticket-row
Job indicator, which has no render clock, keeps measured progress.

List and Started show no Jobs placeholder while the first Jobs read is pending;
the Jobs region mounts only once a page or an error arrives, so a background read
never moves ticket rows under an in-progress click (HS2-SWRKDM). The Workers view
keeps its own "Loading Jobs…" status. When Jobs settle, List and Started retain
the ticket listbox, focused row, scroll position and menu target (HS2-KBGVB7).

### Linked ticket summaries and readers (HS2-4VK4BN)

A ticket summary shows a compact Job indicator when the hosting checkout has Jobs
linked to its qualified connection and native ticket identity. Equal native ids
on other connections or hosts do not match. The newest active Job takes priority
over terminal results; the indicator includes the total linked Job count.

The ticket inspector and reader header show linked Job status, progress and ETA.
Activating that link scrolls to and focuses the shared Job disclosure in the
existing content pane. Expanded steps and bounded output stay in scrolling
content, including pushed phone readers, so they cannot grow the fixed header.
All placements share expansion and hosting-resource updates without polling.
Dismissal or retention removes the link when no linked Jobs remain.

### Workers System columns (HS2-3Y8HQF)

Workers shows one named System column for each host with projects mounted in the
client, before its worker columns. Local projects share This Computer; remote
projects group by their reviewed binding identity, never by checkout ids or
human labels. Multiple open projects on one host retain named sections and their
own Job resources. Closing a project removes its section; closing its last
project removes that System column.

Each System column uses the shared Job summary and capability actions, one
vertical scroller and the existing responsive column track. Jobs remain outside
ticket listboxes and appear even when there are no workers. Loading, failed reads
and empty Job snapshots remain distinct. While System columns are visible, the
Workers status region still reports loading, unknown availability or a confirmed
zero-worker count independently of Job data (HS2-79N4BC). Existing native streams
refresh all mounted resources; this adds no discovery or polling.

## 33.6 Implementation boundaries

The core model and local store are HS2-GCHX8V; CLI commands HS2-V4Q2MA;
lightweight monitor HS2-5TC1GQ; server REST and change stream HS2-WPFWS8; MCP
HS2-B2PAVJ. Client placement is HS2-JR20NM, the ticket header link HS2-4VK4BN,
and Workers System columns HS2-3Y8HQF. Test-runner parsers are HS2-YD292M;
CI watch HS2-3R9V0R; result summary HS2-BDH12X; notification HS2-FCBYC8;
project-command consolidation HS2-YT619Z. Their implementation tickets may
refine protocol field names without changing the behavior or state transitions
above.

## 33.7 Core crate as shipped (HS2-GCHX8V)

`crates/hotsheet-jobs` is a library with no server or ticket-store dependency. It
reads time and mints ids only through injected `Clock` and `IdSource` values.

**Files.** `${HOTSHEET_HOME}/jobs/<checkout-component>/` holds a `.lock` file, a `revision`
counter that grows with every change in the checkout, a `history.json` of recent
successful durations by job key, and one `<ulid>/` directory for each Job with
`job.json` and `feed.jsonl`. On Unix, creating a checkout directory sets the Jobs
root and that checkout directory to mode `0700`. Each child Job directory uses
the platform's normal creation permissions (including the Unix umask), inside
that private parent; existing checkout directories are not chmodded on each
access. Windows uses inherited filesystem permissions (HS2-54WH8X).
`job.json` carries `version: 1`; any other version is rejected and never
rewritten or removed. Feed text is stored only in `feed.jsonl`.

**Checkout identity (HS2-V9JF3Z).** Checkout IDs of at most 128 ASCII characters
retain their existing directory names. A longer registered ID uses the component
`~checkout-<sha256>` (the lowercase SHA-256 digest of the complete ID), with a
sibling `~checkout-<sha256>.checkout-id` file containing the exact ID. The store
publishes the complete identity atomically before creating the data directory,
syncs the parent directory on Unix before first data creation, and checks the
binding on reads and writes. A restart can reuse a published marker
if data creation was interrupted. An orphan directory or invalid/conflicting
marker cannot be adopted. Enumeration recovers the full ID from the verified
binding. Job records, API/CLI/MCP responses, events and ticket routing retain the
complete registered identity, including checkout-scoped socket and long-poll replay.
The same mapping is used independently under
`job-results` and `notification-job-outcomes`, with no migration of short paths.

**Leases.** `acquire` moves a `queued` Job to `running` or `waiting` and returns a
token of owner and generation. Every producer write presents the token and renews
the lease. A token from an earlier generation, or from another owner, is refused.
A producer may also number its reports; a report at or below the last accepted
number is refused. The default lease is 60 seconds.

**Stalled and lost.** `stalled` is a derived liveness, not a stored status: the
Job is active and its lease has expired. A late renewal makes it live again.
`reconcile` turns a stalled Job into `lost` after a further 5 minutes, or at once
when the owner probe reports that the process-journal launch has ended. A probe
that confirms a live owner prevents the loss. A `lost` watch Job can be acquired
again by presenting the same external operation; a stalled watch Job can be taken
over the same way, which applies the `lost` and reattach edges in one locked step.

The detached validation runner carries the exact launch id allocated by its parent
into its Job lease (HS2-X6Q8ZJ). The parent records the same id in the process journal
and records the runner exit when reaped. The production monitor reloads that journal
once per reconciliation pass, as the CLI list does, so an ended launch becomes lost
after lease expiry without waiting for the generic grace period. An unended or missing
record, an old launch spec without an id, or an unreadable journal keeps lease-only
recovery; none is treated as proof that a PID still belongs to the original process.

**Outcomes and cancellation.** An identical repeated outcome from the same lease
is accepted without a write; any different repeat is a rejected transition. A
cancel request on a `queued` Job cancels it at once, because no producer has
started. On an active Job the request is only recorded: the producer confirms it,
or reports the failure, which clears the request and keeps the prior state. A
kind without the `cancel`, `retry`, or `open_url` capability refuses that action.
Recording a cancellation that was observed needs no capability. Stop watching is
a separate request that every watch Job accepts: the Job ends as `cancelled` with
`refs.cancel = stopped_watching`, and its external operation is left alone. Users
reach it as `hotsheet-cli job stop-watching <id>`, `POST /{id}/stop-watching`, the
`hotsheet_job_stop_watching` MCP tool and the Stop Watching action on every
unfinished watch Job (HS2-R31A38). A repeated request answers with the Job, and
any other Job kind refuses it as `job_unsupported`. A producer that stops deliberately releases its lease, so the Job reads as stalled
at once.

**Steps and ETA.** A producer replaces the whole step tree in one report, as a
nested tree or as parent-linked steps. A tree holds at most 512 steps in 8
levels. The history estimate is the median of the last 16 successful durations of
the job key and needs at least 3 of them.

**Feed.** One producer update appends at most 256 lines of at most 4096 bytes each. A
feed report (CLI `job feed`, MCP `hotsheet_job_feed`, REST `jobs/report`) is bounded
by its text instead: up to 1 MiB, appended in one atomic write, so it is accepted whole
or refused with nothing appended, and a line over 4096 bytes continues on further lines
(HS2-3HV327). A feed is capped at 256 KiB per Job; reaching the cap drops the oldest
entries down to half the cap. A write larger than the whole cap keeps only its newest
entries; the older ones still take their sequence numbers. A reader behind the retained
range gets one gap, then the retained entries.

**Retention.** `succeeded` and `cancelled` Jobs are removed 15 minutes after they
finish; `failed` and `lost` Jobs after 24 hours. A checkout holds at most 64 Jobs.
A create at the cap removes the oldest finished Job, and is refused when every
Job is unfinished. Retention runs on create and on `reconcile`, which also removes
abandoned temporary files, unfinished creates, and damaged records.

## 33.8 Watch monitor as shipped (HS2-5TC1GQ)

A watch Job is hosted by the **monitor**, a background `hotsheet-cli` process. It
owns no work. It observes an external operation through a watch source, renews
the Job's lease, and writes what it sees to the Job store. It needs no server.

**One monitor per machine home.** One process serves every watch Job in every
checkout under `${HOTSHEET_HOME}/jobs/`, instead of one process for each Job. It
holds a file lock for its whole life, so a second monitor cannot start, and the
operating system frees the lock however the process ends. The reasons for this
choice are a fixed cost and one place to apply backoff: the number of watched
operations does not change the number of processes or directory watchers, and a
provider's rate budget is spent by one poller. The cost of the choice is that a
monitor crash stalls every watch Job at once; the next start recovers them all.
A status read takes only a shared hold on that lock, which the monitor's
exclusive hold refuses and other status reads do not (HS2-XQ4G12). A starting
monitor that finds the lock busy with status reads alone retries for up to 5
seconds, rather than leaving as though another monitor ran. Racing starts
therefore always end with one monitor. A start reads the previous monitor's
details before it checks that the slot is free, so it never mistakes a monitor
that another start launched meanwhile for a dead one.
Measured on macOS arm64 with a debug build: about 18 MB resident, and about 10 ms
of processor time in 45 seconds while watching one waiting Job, which made 3 polls
and 2 lease renewals in that time. A monitor with no Job to serve exits after 30
seconds.

**Commands.** `hotsheet-cli job watch start` starts the monitor when none is
running and prints the running monitor either way. `job watch stop` stops it and
is a no-op when none is running. `job watch status` reports it. Stopping is
cooperative: the command leaves a request addressed to that monitor's owner id,
and no process id is signalled. A stopped monitor releases its leases, so its
Jobs read as stalled at once and the next start resumes them without waiting.
A monitor also stops once its lock file is removed or replaced, for example when
its machine home is deleted under it (HS2-J8ZVCY). It checks each time it wakes,
and a change in the Job directory wakes it. Another monitor may already hold the
new slot, so the old one leaves the slot's files alone.
On Windows it compares the file named by the lock path with its still-held handle.
An unavailable identity leaves the monitor running (HS2-H0CK0R).
A monitor's details are bound to its own generation (HS2-P2YB7T). Each monitor
also locks a file whose randomly chosen name no other monitor uses, and publishes
a record naming that file and the identity of the slot lock file it holds.
Status, start and stop trust the record only while that generation is still
locked and the slot lock they found held is the one the record names. A
successor that holds the slot but has not published yet therefore reads as
running with no details, and a start waits for its details, rather than
reporting the monitor that left. Stop requests go to a file named for the
owner, so a late request for an earlier monitor cannot replace one the current
monitor has yet to act on. A stopping monitor removes only its own generation
file and its own request; the shared records stay, inert, because a successor
may already own them. A new monitor clears the requests and dead generation
files earlier monitors left before it publishes. For monitors and commands of
earlier versions, the monitor still writes `.monitor.json` and the shared
`.monitor.stop`, and a command reports an earlier-version monitor's
`.monitor.json` when no bound record exists, or when that file is newer than the
last record and names another owner.
A monitor started by a test fixture also stops, and releases its leases, when the
test runner named by `HOTSHEET_TEST_SERVER_OWNER_PID` exits (HS2-PGA8Z8, the
test-owner convention of [04](04-core-server-cli.md), HS2-BNGHKM). It inherits the
variable from the server or CLI that starts it and checks the owner every 250 ms
while it waits. A monitor whose owner is already gone claims nothing, and an
invalid value is refused. A fixture killed before its cleanup leaves its home and
its never-finishing watch Jobs behind, so without this neither the deleted-home
exit nor the idle exit fires. Production hosts never set the variable.
`job list` and `job show` print Jobs as JSON with their derived liveness,
progress, and ETA; `job list` first turns expired producers into `lost` and
applies retention. The launch of the monitor is recorded in the process journal
with the purpose `job_monitor`. The same start is made by the server and the MCP
backend when an orchestration CI gate waits on a watch (HS2-VVHVF0,
[26](26-orchestration-projects.md) §26.13); it is one shared workflow,
`DetachedJobMonitor`, which finds `hotsheet-cli` beside the running binary.

**Serving a Job.** The monitor serves a watch Job when it has a source for the
Job's kind and the Job records its external operation. It attaches to a `queued`
Job, reattaches to a `lost` one, and takes over one whose lease has expired, each
time under a new lease generation. It wakes on a file change under the Job
directory, or when a renewal or poll is due; it does not rescan on a timer. A
step with nothing due writes nothing. It renews each lease at a third of the
lease length, whether or not a poll is due.

**Polling.** A source may answer a poll with "not modified" when the provider
supports conditional requests. The first poll is immediate. The delay is 15
seconds after a poll that saw a change, grows by half after each unchanged poll
up to 2 minutes, and returns to 15 seconds on the next change. A failed poll
doubles the delay up to 5 minutes, or waits as long as the provider asks when
that is longer; the Job stays live and shows `latest.watch = retrying` until a
poll succeeds.

**Unreachable provider (HS2-SG75V9).** A failed poll also records why and since
when, with the same shape as an orchestration run's `unreachable` (§26,
HS2-7QHWHJ): `latest.unreachable_since` is the outage start in epoch
milliseconds and `latest.unreachable_reason` the reason code of the most recent
failure. The start is set by the first failure and read back from the Job, so
later failures and a new monitor keep it; a different reason replaces the code but
keeps the start. The first poll that succeeds, including an unchanged one, clears
all three values. The codes, shared by every CI source through one status
classification:

| Code           | Meaning                                                                       |
| -------------- | ----------------------------------------------------------------------------- |
| `offline`      | No answer: no network, a name that does not resolve, a timeout                |
| `credentials`  | 401 or 403, Azure DevOps' 203 sign-in page, or no token or host is configured |
| `rate_limited` | 429, or a 403 that names when a spent rate limit resets                       |
| `server`       | Any other refused status, or an answer the source cannot read                 |

Recording the outage keeps the Job live until the give-up bound below. An
operation that no longer exists fails the Job. Polling stops when the Job
finishes, is cancelled, or is no longer held by this monitor.

**Giving up on an unreachable provider (HS2-405WN6).** Each failed poll also
counts itself in `latest.unreachable_polls`, which belongs to the outage start:
it is read back from the Job, so a new monitor continues it, and the first poll
that succeeds clears it with the other outage values. A watch is given up only
when **both** bounds hold: the outage has lasted at least 7 days since
`unreachable_since`, **and** at least 72 polls were actually attempted and failed
in it (about 6 hours of awake polling at the 5-minute ceiling). A machine that
sleeps or stays powered off attempts no polls, so waking up past the wall-time
bound counts one failed poll, not a week of them. The failing poll that meets both
bounds finishes the Job as `failed` with:

- `refs.watch = unreachable`, plus `refs.unreachable_since`,
  `refs.unreachable_reason` and `refs.unreachable_polls` from the outage;
- the summary "Gave up: the provider stayed unreachable (<reason>) through <n>
  failed polls; watch again once it is back".

The outcome has no `gate`, so a CI gate reads the Job as `unknown` (§33.9). The
usual failed-Job notification reports it, and retry or `job ci watch --rewatch`
starts a new linked Job with no outage recorded and the same run floor. Every
failed poll writes the Job once, at most one write per backed-off poll. The Job
details keep the "Provider: unreachable since …" line and never show the poll
count. `job cancel` and stop watching remain the way to end a watch sooner. A
Job holds at most 12 latest values, raised from 8 so a CI source's own values
and the four outage values fit together.

**Cancel and stop watching.** For a cancel request the monitor asks the source
once. If the provider accepts, the Job becomes `cancelled` when a later poll
reports it. If the source cannot cancel, or the provider refuses, the request is
cleared and the reason is recorded; the Job keeps its state. For a stop-watching
request the monitor ends the Job as `cancelled` with
`refs.cancel = stopped_watching` and never contacts the provider.

**Recovery.** If the monitor dies, its Jobs keep their state, read as stalled
when the lease runs out, and become `lost` after the grace window. A new monitor
reattaches to the same external operation; a message from the old monitor is
then refused by its lease generation. A monitor that was paused past its
lease, for example on a sleeping machine, renews its leases before it reconciles,
so it keeps its Jobs when no other monitor took them.

## 33.9 GitHub Actions CI watch as shipped (HS2-3R9V0R)

A CI watch is a watch Job of kind `github-actions` that follows the **CI gate**
of one commit. Its target is a repository, a full commit SHA, a workflow name
(default `CI`), and a shipping branch (default `main`). The gate has the meaning
of `scripts/ci-gate.mjs status --covers <sha>`: only push and `workflow_dispatch`
runs of that workflow on that branch count (HS2-WKEN4X: Hot Sheet 2 dispatches its full
`CI` run on main), never scheduled or pull-request runs, and a run **covers** the commit when its head is the commit or
a descendant of it.

The status command checks the 20 most recent runs for a completed success
before falling back to 20 results from GitHub's success-filtered listing. Both
pages use the same local workflow, branch, event, result and commit validation
(HS2-C7WNH7).

| Gate         | Meaning                                                                                                                                                                                                             | Job status  |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------- |
| `pending`    | No covering run exists yet, or the newest covering run is queued or in progress.                                                                                                                                    | active      |
| `green`      | A successful covering run exists.                                                                                                                                                                                   | `succeeded` |
| `red`        | The newest covering run failed, timed out, failed to start, or needs action.                                                                                                                                        | `failed`    |
| `cancelled`  | The newest covering run was cancelled and nothing newer covers the commit, or watching was stopped.                                                                                                                 | `cancelled` |
| `superseded` | The newest run on the branch is on a line that does not contain the commit, so no run can cover it. A walk the per-poll lookup budget cut short is not superseded yet (HS2-2RHDGQ).                                 | `failed`    |
| `unknown`    | No watch Job exists for the target, its observer was lost, the provider never learned the commit, the provider stayed unreachable past the give-up bound (HS2-405WN6), or the watch failed for an unrelated reason. | any other   |

A run that the provider cancelled because a newer push replaced it keeps the gate
`pending` while the newer covering run is running. A covering run that was
skipped or neutral is not a failure and not the green run the gate needs, so the
gate stays `pending`.

**Steps, ETA, and links.** The steps are the jobs of the newest covering run;
an in-progress job counts its completed steps. The producer ETA of a run in
progress is its start plus the median duration of at least 3 of the last 10
successful runs of the same workflow in the listing. GitHub uses run durations
for this estimate, beginning at the covering run’s start time (HS2-Z6R8JT).
Waiting CI watches have no history ETA.
The Job publishes the run's page as its URL. When GitHub Actions has no covering
run URL, the watch can publish the repository's Actions page on its configured
web host. Both local and remote Jobs use the same Open action (HS2-Z6R8JT). The
Job carries the qualified ticket that waits on the gate, when the caller names one,
and the commit. The outcome holds identifiers only: the gate, the commit,
repository, branch, and workflow, and the run's id, attempt, head commit,
conclusion, and URL, and the run's `created_at` and, once it completed, `updated_at` as
`run_created_ms` and `run_updated_ms` (HS2-CC7TCB). `ci_outcome` returns that record for the ticket result
summary (HS2-BDH12X), the notification (HS2-FCBYC8), and orchestration. The server
also starts this watch for a reported main CI run still in flight and records its
verdict as the finished run ([32](32-notifier-plugins.md) §32.8.5, HS2-CC7TCB).

**Provider access.** The monitor lists the branch's runs and the jobs of the
run it follows, both with conditional requests, so an unchanged answer costs no
rate limit and writes nothing. It reads one page of up to 30 runs, then filters
for the requested workflow; it does not follow pagination. Run jobs and artifacts
also use one page, of up to 100 entries each. Older runs and later-page steps or
artifacts therefore are not observed by that poll (HS2-54WH8X).
Whether a newer run's head contains the commit
comes from the provider's compare endpoint; an answer is kept for the life of the
monitor, and one poll starts at most 5 such lookups. A commit the provider does
not know yet waits for its run. When the compare endpoint still does not know the
commit 30 minutes after the watch Job was created (a mistyped SHA, or a commit
that was never pushed), the Job fails with gate `unknown` and the summary
`<short sha> is not known to <repo> after 30 minutes`, so it stops polling
(HS2-XGV2J9). `--rewatch` starts a new watch once the commit is pushed. A repository that cannot be read fails the Job
with gate `unknown`. The HTTP client takes its token from `GH_TOKEN` or
`GITHUB_TOKEN`, otherwise from `gh auth token`; the token is never written to a
Job, a log, or the process journal. A failed `gh auth token` is not tried again
for 15 minutes. `HOTSHEET_GITHUB_API_URL` selects a GitHub
Enterprise Server API root; a root that is not HTTPS is refused unless it is on
this machine.

**Cancel and stop watching.** Cancel asks the provider to cancel the run only
when the newest covering run is the commit's own run and is not finished. A
covering run that belongs to a newer commit is never cancelled. When the
provider refuses, the reason is recorded and the Job keeps running. Stop
watching ends the Job as `cancelled` and never contacts the provider. The CLI
declares the cancel capability unless `--no-cancel` is given; the library
default does not declare it.

**Commands.** `hotsheet-cli job watch ci --commit <sha>` starts or finds the
watch and makes sure the monitor runs; repeating it changes nothing. `--repo`
defaults to the checkout's `origin` remote. `--ticket <connection_id>:<native_id>`
links the waiting ticket. Without `--ticket`, the CLI queries the registered
checkout's linked Git source indexes for Started tickets in `final_testing`
whose latest valid `CI gate commit: <full sha>` note marker names the watched
commit (HS2-YRGD70). Exactly one match supplies the qualified ticket link for a
new watch. Zero matches leave it unlinked. Multiple matches return a null `job`
and next steps without creating a watch; the JSON `ticket_candidates` array lists
matching connection ids, ticket ULIDs and slugs so the caller can choose explicitly.
Non-Git sources are not searched. Source
identity or index errors are reported rather than silently selecting a partial
match. An explicit `--ticket` bypasses discovery; repeated calls preserve an
existing watch's original link. `--rewatch` watches again after a `red` or `cancelled`
verdict in a new Job that is linked to the old one and ignores the run already
judged, so a pushed fix or a re-run can turn the gate green. A run older than the
judged one counts again while it re-runs or once it succeeds, so re-running the
commit's own run after a newer covering run failed is judged; its earlier failure is
not replayed (HS2-YZF34M, also for GitLab, Azure Pipelines and Bitbucket); without it, a
retained verdict is returned unchanged. `job watch gate --commit <sha>` prints the
gate from the local store without contacting the provider, and
`--wait-seconds <n>` blocks until a verdict or the timeout by waiting on the
store's file changes.

**Use from another crate.** `hotsheet_jobs` exports `CiTarget`,
`ensure_ci_watch` and `rewatch_ci` (find or create under the checkout lock, so
concurrent callers get one Job), `gate_state` (returning `GateState` with the Job
id and the store revision), `wait_for_gate_change`, `JobStore::wait_for_change`,
`JobStore::wait_for_change_keeping` with its `KeptWaiter` (§33.10),
`ci_outcome`, and `ensure_monitor_running`. A caller that creates a watch must
make sure the monitor runs; the CLI does, and other callers are HS2-DVJTQN.

## 33.10 File watchers and change waiters (HS2-N1QDZW)

Every wait in the command-line runtime that wakes on a file change starts its
platform file watcher through `hotsheet_jobs::watch::PathWatcher`. It takes all of
the waiter's paths, each with its own depth, registers them, and then starts the
watcher once. `PathWatcher::add` registers one more path later; the worker view
uses it for a settings directory that did not exist when the wait began.

The reason is the macOS backend. A watcher there is one event stream for all of
its paths, and starting or stopping a stream is a call into the system file-event
service. The watcher library restarted the stream for each path, so a
`coordination wait` over four paths made four starts and three stops before it
reported readiness. The measurements and the trace are in
[file-watcher-start-cost-2026-11-12.md](file-watcher-start-cost-2026-11-12.md).

- **Callers.** `coordination wait` (`Coordinator::next`), the worker view watch,
  and `ChangeWaiter`, which the run event feed, the scheduler follower, the
  monitor and the Job store waits use.
- **Long-lived watchers (HS2-654VBY).** The server's repository watcher, its
  orchestration-settings watcher, the Claude transcript follower and the Codex
  rollout follower start through `PathWatcher` too, so `hotsheet-aitools` depends
  on this crate; a separate watcher crate was not worth its build plumbing for one
  module. `PathWatcher::change` stops and starts paths in one registration, which
  the Codex follower uses as it moves from its home to `sessions/` to the rollout.
  Platform registrations, before and after, for one start of each:

  | Watcher                                                          | Before            | After |
  | ---------------------------------------------------------------- | ----------------- | ----- |
  | Repository, linked worktree (root, Git dir, common dir)          | 3                 | 1     |
  | Repository, ordinary checkout                                    | 1                 | 1     |
  | Claude transcript, session directory present                     | 2                 | 1     |
  | Codex rollout, home then `sessions/` then rollout                | 5                 | 3     |
  | Orchestration settings, every directory present                  | one per directory | 1     |
  | Orchestration settings, each event while `.hotsheet2` is missing | one more          | 0     |

  The server keeps a native watcher of its own only for a ticket store, over one
  path, and polling watchers, which have no stream to restart; a policy test pins
  this.

- **Platforms.** macOS uses `notify` 8.2 (`notify-batched` in the workspace
  manifest), whose `paths_mut` registers several paths before one start. Linux
  and Windows watch each path separately and have no stream to restart, so they
  keep `notify` 6 and its per-path call; their code path did not change. The
  event types `hotsheet_jobs::watch` exports are those of the library in use.
- **`ChangeWaiter`.** It watches one or several directories recursively and wakes
  on a content change; reads and lock files are not changes. A change that
  arrives between two waits ends the next wait at once, and several events of one
  write are one wake. Every wait also ends at a one-second local re-check, which
  reads files and sends no request. A waiter whose platform watcher could not
  start waits out that re-check instead of returning at once.
- **Followers keep their waiter.** `JobStore::wait_for_change` starts a waiter
  for one call. A caller that waits step after step passes a `KeptWaiter` to
  `JobStore::wait_for_change_keeping`, which keeps the waiter of that checkout
  directory between calls: `wait_for_gate_change`, the orchestration gate
  follower (`GithubActionsGates`) and the speculation gate probe do. The kept
  waiter is replaced when the directory was removed and created again or when
  another checkout is asked for, and a second thread that waits through the same
  `KeptWaiter` at the same moment uses a waiter of its own. A directory's identity
  is its device, inode and birth time on Unix, and its volume serial number, file
  index and creation time on Windows (HS2-H6E3RB); before that Windows kept
  nothing and started a watcher for every step.
- **Never waiting on the platform (HS2-F6F42W).** On a loaded Mac the file-event
  service delivered events in 3 to 14 ms but took up to 7 s to start a stream, 4
  to 19 s to restart one (adding or moving a path) and up to 46 s to stop one; the
  `notify` 8 backend's stop also calls `FSEventsPurgeEventsForDeviceUpToEventId`, a
  device-wide call that serializes every stop on the machine. So the waits and
  followers start through `hotsheet_jobs::watch::BackgroundWatcher`, which starts,
  changes and stops the stream on its own thread and returns at once. It reports
  `WatchStatus::Live` once a start or change has taken effect, and the owner reads
  again then, because the stream did not report what changed before. A refused
  start or change is retried with a bounded backoff (100 ms doubling to 5 s),
  reporting `WatchStatus::Refused` at each attempt so the owner keeps reading;
  nothing gives up silently. Until the stream is live, `BackgroundWatcher::recheck`
  asks the owner to read again every second (local files only), as `ChangeWaiter`'s
  safety re-check does, since no event reports a change meanwhile. Every owner reads once before the stream exists:
  - `ChangeWaiter::starting` (HS2-WD475E) and `ChangeWaiter::watching`, which
    still returns only once the stream is live or refused once, share it; going
    live ends the next wait, and dropping a waiter never waits for the stop;
  - `coordination wait` and the worker view watch read at once and treat going
    live (or a refusal) as a rescan event (`watch::rescan_event`). They start
    `BackgroundWatcher::start_proven` (HS2-HQJTR6): going live waits until the
    stream delivers a probe (`.hotsheet-watch-probe.*.tmp`, removed at once)
    written into the coordination directory after each start or change, since a
    backlogged `fseventsd` accepts a registration and then holds its events for
    minutes. Until the probe arrives the re-check keeps reading; an unanswered
    probe is written again after 1 s, doubling to 30 s; probes never reach the
    owner; an unwritable directory trusts the started stream as before. A
    backlog that begins after the proof is covered by producer notification
    (HS2-6YGPF9): pool writers signal both waiters directly over
    `hotsheet_jobs::wake` (per-pool datagram sockets in a private `/tmp`
    channel; `docs/03-indexing-and-query.md` describes it), beside these file
    events, and ticket-store writers signal them over the store's own channel
    (HS2-WMTD66);
  - the Codex rollout follower moves its subscription without waiting, and a
    dropped follower releases its callback at once;
  - the Claude transcript follower (HS2-PTK0CK) keeps its single recursive macOS
    stream and leaves retries to the shared watcher;
  - the orchestration-settings watcher queues new directories on the shared
    watcher, which replaced its own restart thread;
  - a target-store watch records every ticket file modified since it was asked
    for once its stream is live.
    The server's repository watcher already starts on a thread of its own behind its
    Git-status bridge and keeps that design. Avoiding the device-wide purge on stop
    would mean patching or forking `notify`, which was not done; the measurements
    and the options are recorded on HS2-F6F42W.
- **Not covered.** The server's ticket watcher and the Claude and Codex usage
  followers still call the library per path (HS2-654VBY). The workspace
  carries two versions of the library until it can move as one (HS2-7JKZET).

## 33.11 GitLab CI watch as shipped (HS2-TPAHYA)

A `gitlab-ci` watch Job follows one commit's CI gate exactly as §33.9 describes for
GitHub Actions, through the same machine monitor and the same CI gate API
(`ensure_ci_watch`, `gate_state`, `gate_of`); `CiTarget` carries the provider, and the
Job kind and external system are `gitlab-ci`.

- **Target.** The project's full path (two to twenty segments), the commit, a pipeline
  `name` or `*` for any, and the branch. The external reference has the same parts
  as GitHub's.
- **Provider calls** (relative to `/api/v4`): the branch's push pipelines, newest first
  (`projects/:path/pipelines?ref=&source=push`, conditional by ETag); the pipeline's
  jobs as steps (`stage: name`); ancestry by `repository/merge_base` of the commit and
  a pipeline head (the head covers the commit when the merge base is the commit),
  cached, at most five per poll; cancel by `POST .../pipelines/:id/cancel`, only for
  the commit's own unfinished pipeline.
- **Verdicts.** `success` is green; `failed` red; `canceled` cancelled; `skipped` and
  `manual` are no verdict; the rest wait or run. A retried pipeline keeps its id, so
  a rewatch ignores a judged pipeline by id. Outcome refs have the same keys as
  GitHub's, with `run_attempt` 1 and the pipeline's `created_at` and, once it
  finished, `updated_at` as `run_created_ms` and `run_updated_ms` (HS2-E9M4CE); no
  artifact digest exists to record.
- **Credentials.** `GITLAB_TOKEN`, sent as `PRIVATE-TOKEN`, kept in memory only;
  without it, the signed-in `glab` CLI's token for the API root's host
  (`glab config get token --host <host>`, one journaled launch, a failure remembered
  for 15 minutes, read again after a 401; HS2-RTEQ7R). `job watch status` reports
  `gitlab_token` as `GITLAB_TOKEN`, `glab` or `null`, never the token. The API root is
  `HOTSHEET_GITLAB_API_URL` (default `https://gitlab.com/api/v4`), HTTPS except
  loopback HTTP for tests.
- **Unknown commits (HS2-9XRYV2).** A merge-base 400/404 is retried rather than
  cached. If no pipeline covers the commit and that response still occurs at least
  30 minutes after Job creation, the watch fails with gate `unknown` and summary
  `<short sha> is not known to <repo> after 30 minutes`. The deadline survives
  monitor restarts and unchanged pipeline responses. Empty lists, known older
  commits, deferred lookups and transient failures do not establish an unknown
  commit. Buildkite and CircleCI can observe the same response through their
  repository host, but their equivalent deadline is tracked in HS2-QYPNPD.

## 33.11a Buildkite and CircleCI watches as shipped (HS2-17HVNP)

`buildkite` and `circleci` watch Jobs follow one commit's CI gate like §33.9 and §33.11,
through the same machine monitor, CI gate API and REST port. Neither provider's API
exposes repository ancestry. Without a repository host (below), these gates attest
**exact coverage only**: a build or pipeline counts only when it was built from the
watched commit itself on the target branch, a later commit's green never covers it,
and the gate is never superseded.

- **Ancestry through the repository host (HS2-56MTYN).** The provider names the
  repository it builds: Buildkite's pipeline (`GET organizations/:org/pipelines/:pipeline`,
  `repository`) and CircleCI's project (`GET project/:slug`, `vcs_info.vcs_url`), read
  once per monitor. When that repository is on `github.com` or on the host of
  `HOTSHEET_GITLAB_API_URL` (default `gitlab.com`), the monitor asks that host, with
  this machine's GitHub or GitLab credentials (§33.9, §33.11), how a later build's
  head relates to the commit: GitHub's compare status (`ahead`/`identical` contains
  it, `behind` is older, `diverged` another line) or GitLab's merge base. The branch's
  newest builds (Buildkite `builds?branch=` without `commit=`; CircleCI's branch
  pipelines) are walked newest first like the GitHub Actions watch: a containing
  head covers the commit as `Coverage::Ancestor` evidence (`run_head_sha` is that
  head), another line is passed over, and an older or unknown head ends the walk. The
  commit's own builds always cover it. A `passed` (Buildkite) or succeeded (CircleCI)
  covering build is green; otherwise the newest covering one decides. A newest build
  on another line with nothing covering supersedes the gate (`gate` `superseded`). At
  most five lookups per poll; a walk left unfinished is neither green nor superseded
  and is judged again next poll. Answers are kept, except an unknown commit (GitHub
  404, GitLab 400/404), which is asked again. If no run covers the commit and the
  host still explicitly reports it unknown at least 30 minutes after Job creation,
  the pending watch fails with gate `unknown` and stops polling (HS2-QYPNPD). The
  deadline survives monitor restart and unchanged list responses; recovery
  before it can still produce a covering verdict. Empty lists, known older heads,
  exhausted lookup budgets, transient errors and exact-only hosts do not trigger
  this timeout. A repository elsewhere (Bitbucket,
  GitHub Enterprise, another host) or a 403 on the pipeline or project read keeps
  exact coverage; 404 ends the watch, and 429 or server errors on any of these reads
  (and 401/403 from the repository host) are retried. Cancel reaches only the
  commit's own build or pipeline, never a later one that covers it. Live providers
  have not been checked (HS2-GCJPJ6).

- **Buildkite** ([REST builds API](https://buildkite.com/docs/apis/rest-api/builds)).
  The target names the pipeline as `organization/pipeline` slugs, and the workflow is
  always `*`. Each poll lists `organizations/:org/pipelines/:pipeline/builds?branch=&commit=`
  and ignores pull request builds. A `passed` build of the commit is green; otherwise
  the newest build decides: `failed` is red, `canceled` is cancelled, and other states
  wait or run (`running`, `failing`, `canceling`). Non-wait jobs are the steps. Cancel
  is `PUT .../builds/:number/cancel`, sent only for the commit's own unfinished build.
  A rebuild is a new build number, so a rewatch ignores a judged build by number.
- **CircleCI** ([API v2](https://circleci.com/docs/api/v2/index.html)). The target names
  the project slug `vcs/organization/project` (`gh`, `github`, `bb`, `bitbucket` or
  `circleci`) and either one workflow name or `*` for every workflow. Each poll reads
  `project/:slug/pipeline?branch=` and keeps the pipelines whose `vcs.revision` is the
  commit. It then reads `pipeline/:id/workflow`, where the newest workflow of each name
  counts, a finished set is cached, and an errored pipeline is red. The counted
  workflows' jobs (`workflow/:id/job`) are the steps. Every counted workflow succeeding
  is green; any failure is red, and a cancellation is cancelled. Cancel is
  `POST workflow/:id/cancel` for the commit's unfinished counted workflows. The run
  floor is the pipeline number. Pipeline, workflow and job lists each read only
  their first response page; `next_page_token` is not followed. One poll examines
  at most three covering pipelines and reads job lists for at most four counted
  workflows of the selected pipeline, then caps the step tree at 512 entries.
  Pipelines and workflows beyond those bounds may be absent from the verdict or
  step display; these are per-poll work limits, not a promise to page through the
  rest on a later poll (HS2-54WH8X).
- **Outcome.** Refs have GitHub's keys, with `run_attempt` 1 and `run_head_sha` the
  head that was built: the commit itself, or (HS2-56MTYN) a later head containing it.
  No artifact digest is recorded.
- **Credentials.** `BUILDKITE_API_TOKEN` is sent as `Authorization: Bearer`, and
  `CIRCLECI_TOKEN` as `Circle-Token`. Both are kept in memory only. `job watch status`
  reports `buildkite_token` and `circleci_token` as the variable name or `null`. The API
  roots are `HOTSHEET_BUILDKITE_API_URL` (default `https://api.buildkite.com/v2`) and
  `HOTSHEET_CIRCLECI_API_URL` (default `https://circleci.com/api/v2`), HTTPS except
  loopback HTTP. A 429 waits for `Retry-After`, or for Buildkite's `RateLimit-Reset`.

## 33.11b Jenkins watch as shipped (HS2-7H0S8R)

`jenkins` watch Jobs follow one commit's CI gate like §33.11a, through the same machine
monitor, CI gate API and REST port, with **exact coverage only**. Jenkins has no
build-list-by-commit filter and exposes no repository ancestry.

- **Target.** `repository` is the job's full name, one to ten `/`-separated folder and
  job names (letters, digits, `-`, `_`, `.`), and the workflow is always `*`.
- **Reads** ([remote access API](https://www.jenkins.io/doc/book/using/remote-access-api/)).
  Each poll reads `job/<a>/job/<b>/api/json` with a `tree` filter for `_class` and the
  30 newest builds' `number`, `result`, `building`, `url` and the Git plugin's
  `BuildData` (`lastBuiltRevision.SHA1`, `branch[].name`). When `_class` is a
  multibranch project, the branch job `…/job/<branch>` is read instead (a `/` in the
  branch becomes `%2F` in its name); the class is read once per watch. A branch job
  that is not indexed yet leaves the gate pending.
- **Beyond the newest 30 (HS2-PJ64A4).** When that read is full (30 builds) and holds
  none of the commit's builds, the poll reads deeper slices of `allBuilds` with the
  remote access API's range syntax, `tree=allBuilds[…]{30,130}`, then `{130,230}` and
  `{230,330}`: at most three slices of 100 per poll. A build arriving between reads
  shifts every offset, so builds are de-duplicated by number. The search stops at a
  short or empty slice, at the first slice holding the commit, or at a slice (or a
  first read) reaching a rewatch floor, since nothing older can be judged. A commit
  beyond the budget stays pending, never failed. A Jenkins whose answer leaves
  `allBuilds` out is not asked again during the watch. 404 ends the watch; 401, 403,
  429, server errors and an unreadable answer are retried like the first read.
- **Bounded history (HS2-X9DETR).** Set `HOTSHEET_JENKINS_HISTORY=bounded-newest-100`
  on the watch process with the configured controller. Each poll of the effective
  job reads one filtered `builds[…]{0,100}` page and skips `allBuilds`. A multibranch
  watch still discovers its branch job from the parent on the first read. The
  adapter uses the same commit, branch and rewatch-floor checks. A qualifying build
  beyond the newest 100 leaves the gate pending. This mode increases the first
  page from 30 to 100 and avoids the measured full-history `allBuilds` access.
  An unset or unrecognized value keeps the default history behavior.
- **Live range verification (HS2-HRC3CP).** A disposable, network-isolated Jenkins
  `2.580.3-jdk21` controller used Git `5.11.0`, Pipeline Job
  `1624.ve973eb_34e031`, and Pipeline Multibranch `842.v3a_b_59b_57b_e6e`.
  It ran 132 native freestyle builds and 133 actual multibranch branch builds.
  The newest read returned 30 descending builds in both jobs. `{30,130}`
  returned 100 older builds, `{130,230}` returned the remaining 2 and 3, and
  `{230,330}` returned `allBuilds: []` in both. The multibranch project container
  omitted `allBuilds`. These observations cover that version and job shape.
  The sanitized fixture keeps the endpoints of the large slices and the complete
  short, empty, and omitted responses. Freestyle returned Git `BuildData` for
  the synthetic checkout. The branch Pipeline skipped checkout, so its
  `SCMRevisionAction` alone supplies no exact commit match.
- **Observed controller cost.** The 100-row response was 42,248 bytes for freestyle
  and 37,869 bytes for the branch. Initial Docker loopback reads took 79.500 ms and
  58.266 ms respectively. The medians of seven warmed repetitions were 61.918 ms
  and 60.112 ms. An authorized per-job `purgeCache()` reduced loaded-run counts to
  zero. Each next `{30,130}` query loaded all 132 or 133 runs while returning only
  100 rows, in single cold samples of 163.180 ms and 82.429 ms. Jenkins exposes
  `allBuilds` as a `RunList` over the lazy run map. The bundled Stapler
  `2123.v539a_775c45c3` routes that list through `Range.apply(List)`, which calls
  `size()` before taking the slice. `RunList.size()` walks the backing iterable.
  The watcher caps requests and response rows. Controller work on this cold path
  can range over the full history. These timings describe the local sample.
  HS2-H4W5P6 tracks measurements on larger histories.
  [Jenkins 2.580.3 Job](https://github.com/jenkinsci/jenkins/blob/jenkins-2.580.3/core/src/main/java/hudson/model/Job.java#L723-L741)
  [Jenkins 2.580.3 RunList](https://github.com/jenkinsci/jenkins/blob/jenkins-2.580.3/core/src/main/java/hudson/util/RunList.java)
  [Bundled Stapler sources](https://repo.jenkins-ci.org/releases/org/kohsuke/stapler/stapler/2123.v539a_775c45c3/stapler-2123.v539a_775c45c3-sources.jar)
- **Coverage.** A build counts when one of its `BuildData` actions recorded exactly the
  commit; a pipeline that also checks out a shared library has several. In a plain
  (not multibranch) job that action must also name the branch as `main`,
  `refs/heads/main`, `origin/main` or `refs/remotes/<remote>/main`. A later commit's
  success never covers the commit.
- **Verdict.** A `SUCCESS` build of the commit is green; otherwise the newest build
  decides: `FAILURE` and `UNSTABLE` are red, `ABORTED` is cancelled, and `building`,
  `NOT_BUILT` or an unknown result wait. A rebuild is a new build number, so a rewatch
  ignores a judged build by number.
- **Steps (HS2-SSKBRB).** Jenkins core exposes no stage data. A Pipeline build's stages
  come from the [Pipeline: REST API plugin](https://github.com/jenkinsci/pipeline-stage-view-plugin/blob/master/rest-api/README.md):
  each poll reads `<job>/<number>/wfapi/describe` for the judged build only, and its
  `stages[]` become the steps (`stage-<id>`, labelled with the stage name).
  `SUCCESS` succeeded; `FAILED` and `UNSTABLE` failed; `ABORTED` cancelled;
  `NOT_EXECUTED` skipped; `IN_PROGRESS` and `PAUSED_PENDING_INPUT` active, and the
  first of those is `current_step`; anything else pending. A 404 (the plugin is not
  installed, or the job is not a Pipeline) means no steps, and that job is not asked
  again during the watch. 429 and server errors are retried like a job read; 401, 403
  or an unreadable body leave the last step tree. A finished build's stages are read
  once.
- **Cancel** is `POST <job>/<number>/stop` (a redirect counts as accepted; the stop, like every CI REST write, is sent once without following it, so its credentials are never dropped on the way, HS2-YFF3T3), sent only
  for the commit's own unfinished build.
- **Errors.** 404 for the job ends the watch without a verdict (`unknown`); 401, 403,
  429 and server errors are retried with backoff and keep the last observation.
- **Credentials.** Every Jenkins is self-hosted: `HOTSHEET_JENKINS_URL` names the
  controller (HTTPS, or loopback HTTP), and without it nothing is sent. `JENKINS_USER`
  and the API token `JENKINS_API_TOKEN` go as HTTP Basic, which needs no CSRF crumb.
  They are kept in memory only; `job watch status` reports `jenkins_token` as
  `JENKINS_API_TOKEN` when both are set, otherwise `null`.

## 33.11c Azure Pipelines watch as shipped (HS2-JZ1DD2)

`azure-pipelines` watch Jobs follow one commit's CI gate like §33.11a, through the same
machine monitor, CI gate API and REST port, with **exact coverage only**: the Build
REST API exposes no repository ancestry.

- **Target.** `repository` is `organization/project/definition-id`: the organization
  name, the project name (letters, digits, spaces, `-`, `_`, `.`) and the pipeline
  definition's numeric id. The workflow is always `*`.
- **Reads** ([Builds - List](https://learn.microsoft.com/en-us/rest/api/azure/devops/build/builds/list?view=azure-devops-rest-7.1)).
  Each poll lists `{org}/{project}/_apis/build/builds?definitions=<id>&branchName=refs/heads/<branch>`
  newest first (`queryOrder=queueTimeDescending`, `$top=30`, `api-version=7.1`) and
  keeps the builds whose `sourceVersion` is the commit on that `sourceBranch`; a
  `pullRequest` build never counts. The current build's
  [timeline](https://learn.microsoft.com/en-us/rest/api/azure/devops/build/timeline/get?view=azure-devops-rest-7.1)
  gives the steps (its `Stage` records, or its `Job` records when it has no stages)
  and the current step.
- **Verdict.** A `completed` + `succeeded` build of the commit is green; otherwise the
  newest decides: `failed` and `partiallySucceeded` are red, `canceled` is cancelled,
  `inProgress` and `cancelling` run, and `notStarted`, `postponed`, `none` or an
  unknown value wait. A result is read only once the build is `completed`.
- **Retries.** Rerunning failed stages keeps the build id, so `run_attempt` is the
  timeline's highest record `attempt`. A rewatch ignores the judged build until it is
  retried (a higher attempt) and judges any newer build.
- **Cancel** is `PATCH …/_apis/build/builds/<id>` with `{"status": "cancelling"}`
  ([Update Build](https://learn.microsoft.com/en-us/rest/api/azure/devops/build/builds/update-build?view=azure-devops-rest-7.1)),
  sent only for the commit's own unfinished build.
- **Errors.** 404 ends the watch without a verdict (`unknown`). 203 (Azure DevOps'
  sign-in page for a credential it does not accept), 401, 403, 429 and server errors
  are retried with backoff and keep the last observation.
- **Credentials.** The personal access token `AZURE_DEVOPS_EXT_PAT` (the Azure CLI's
  variable; Build read, and Build read and execute to cancel) goes as HTTP Basic with
  an empty user, kept in memory only. The root is `HOTSHEET_AZURE_DEVOPS_API_URL`
  (default `https://dev.azure.com`), HTTPS except loopback HTTP. `job watch status`
  reports `azure_pipelines_token`.

## 33.11d Bitbucket Pipelines watch as shipped (HS2-BWF72S)

`bitbucket-pipelines` watch Jobs follow one commit's CI gate like §33.11a, through the
same machine monitor, CI gate API and REST port, with **exact coverage only**:
Bitbucket's API exposes no repository ancestry.

- **Target.** `repository` is `workspace/repo_slug`; the workflow is always `*`.
- **Reads** ([pipelines API](https://developer.atlassian.com/cloud/bitbucket/rest/api-group-pipelines/)).
  Each poll lists
  `repositories/<workspace>/<slug>/pipelines/?target.ref_name=<branch>&sort=-created_on&pagelen=30`
  and keeps the branch pipelines (`pipeline_ref_target`, `ref_type` `branch`) whose
  `target.commit.hash` is the commit. Pull request and custom (manually run)
  pipelines never count.
- **Beyond the newest 30 (HS2-EFCEJG).** When that page holds none of the commit's
  pipelines and the listing has more (a `next` link, or a `size` beyond the page),
  the poll adds the documented `target.commit.hash=<sha>` filter. An answer holding
  only the commit's pipelines (or none) shows the filter is honoured and is used; one
  holding other commits, or a 4xx refusal, shows it is not, and the source remembers
  that and pages the branch listing instead: `page=1..3` with `pagelen=100` (the
  documented maximum) per poll, asked by number, de-duplicated by uuid, stopping at an
  empty page, a page with no more, or the first page holding the commit. A commit
  beyond that budget stays pending, never failed. 429 and server errors on these reads
  are retried like the first page. Live Bitbucket has not been checked (HS2-6BVP6M).
- **Steps.** The current pipeline's steps
  (`…/pipelines/<uuid>/steps/`) are the Job's steps.
- **Verdict.** A `COMPLETED` + `SUCCESSFUL` pipeline of the commit is green; otherwise
  the newest decides: `FAILED`, `ERROR` and `EXPIRED` are red, `STOPPED` is cancelled,
  `IN_PROGRESS` runs, and `PENDING` or an unknown value waits. A result is read only
  once the pipeline is `COMPLETED`.
- **Reruns.** A rerun of the whole pipeline is a new build number; rerunning failed
  steps keeps it and raises `run_number`, which is `run_attempt`. A rewatch ignores
  the judged run and judges either. `run_number` on a rerun follows the API
  documentation and is not yet confirmed against live Bitbucket (HS2-6BVP6M).
- **Cancel** is `POST …/pipelines/<uuid>/stopPipeline` (204), sent only for the
  commit's own unfinished pipeline.
- **Outcome.** The API answers no web link for a pipeline, so `run_url` is the
  Bitbucket Cloud page `https://bitbucket.org/<workspace>/<slug>/pipelines/results/<n>`.
- **Errors.** 404 ends the watch without a verdict (`unknown`); 401, 403, 429 and
  server errors are retried with backoff and keep the last observation.
- **Credentials.** A repository or workspace access token `BITBUCKET_ACCESS_TOKEN` goes
  as `Authorization: Bearer`; otherwise `BITBUCKET_USERNAME` with `BITBUCKET_API_TOKEN`
  (an Atlassian API token or an app password) goes as HTTP Basic. They are kept in
  memory only. The root is `HOTSHEET_BITBUCKET_API_URL` (default
  `https://api.bitbucket.org/2.0`), HTTPS except loopback HTTP. `job watch status`
  reports `bitbucket_pipelines_token` as the variable used.

## 33.12 Validation and deployment runners (HS2-BWAPSX)

A hosted validation step or deployment that runs in a detached runner
([26](26-orchestration-projects.md) §26.12, HS2-M7EV18) is shown as an owned Job of
kind `validation-step` under the hosted checkout, found or created by its execution id
(`external.system = validation-step`). The runner holds its lease, renews it at a third
of the lease length while the step runs, and ends it as `succeeded` for exit 0,
`failed` otherwise, or `cancelled`, with `end`, `exit_code` and `duration_ms` refs. The
hosted-validation registry stays the record that keeps an execution from running
twice; the Job only mirrors it. No output enters the Job, which declares no actions.

## 33.13 Headless reporting and owned commands (HS2-V4Q2MA)

`job` and `jobs` are aliases. The commands below accept `--checkout` as an id,
alias, or path, defaulting to the current directory; none needs a ticket store or server.
`jobs ls` aliases `job list`. `jobs show <id>` reads a snapshot, `jobs tail <id>
--after <cursor> --limit <count>` reads one feed page, and `--follow` emits JSON
pages as local file changes arrive, draining the retained feed before exiting
on a terminal Job. Each page includes its cursor and any retention gap.
`jobs dismiss <id>` removes only finished Jobs.

**Reported producers.** `job start --title <title> [--job-key <key>]
[--ticket <connection_id:native_id>]` returns the running Job and
`producer_token` containing `owner` and `generation`. Every subsequent producer
command requires the id plus `--owner` and `--generation` from that response:

- `job step <id> --step <step-id> --label <label> [--parent <step-id>]`
  adds or replaces that step. Optional flags describe status (`--status`), counts
  (`--done` and `--total`), units (`--unit`), and weight (`--weight`). Replacement preserves children and neighboring
  steps; a missing parent or cycle is refused.
- `job progress <id> --step <step-id> --done <count>` changes an existing step's
  measurement. `--total` changes its total, `--clear-total` makes it indeterminate,
  and `--unit` changes the unit. Omitted fields are preserved.
- `job feed <id> <text> [--stream out|err|info]` appends lines. `--stdin` reads
  at most 1 MiB instead of the text argument. The whole text, up to 1 MiB, is one
  atomic report past the core's 256-line update batch; a line over 4096 bytes
  continues on further lines, and a larger input is refused with nothing appended
  (HS2-3HV327).
- `job finish <id> --status succeeded|failed|cancelled [--summary <text>]`
  records the immutable outcome. Identical repeats are harmless; conflicting
  outcomes and late reports are refused.

Step, progress and feed accept optional monotonic `--report-seq`. Step/progress
read-modify-write, sequence validation and lease renewal share the store lock,
so concurrent siblings survive. Every accepted report renews the 60-second
lease; an empty feed can serve as a heartbeat. No background process renews a
reported producer automatically. An outside producer that stops reporting
becomes stalled, then lost under §33.7's reconciliation rules.

Start may register `--pid <pid>` or an existing unended `--launch-id <id>`.
A PID is informational in the private producer control file: it never grants
permission to signal a potentially reused process. A launch id supplies exact
journal evidence to reconciliation; registration alone does not enable cancel.
`--cancel-hook '<JSON argv array>'` enables reported cancellation. The hook
runs directly, without an implicit shell, from the registration directory and
must return success only after cancellation is confirmed. Its default bound
is 30 seconds, configurable with `--cancel-timeout-seconds` from 1 to 300.
Arguments and directory remain in owner-only `producer-control.json`, never
the public Job snapshot, feed, or ticket outcome.

`jobs cancel <id>` records a request. For a reported Job it executes the hook
under a per-Job lock; overlapping requests cannot execute it twice. A durable
attempt marker prevents replaying an uncertain attempt after the cancelling
CLI dies. Hook failure, timeout or uncertainty clears the request and records
a fixed `cancel_failure` while preserving the active status. Recording it is not
a producer report, so it leaves the lease unrenewed: a Stalled Job stays Stalled and
still becomes `lost` on its original schedule (HS2-FTC4FX). A later explicit
request can retry. Hook output is discarded. A finished cancelled Job accepts
repeat cancellation. Jobs without a declared cancel capability refuse it.
Watch cancellation remains the monitor's provider operation.

**Owned commands.** `job run --title <title> [--job-key <key>]
[--ticket <connection_id:native_id>] -- <program> <args...>` runs in the
foreground in the invoking working directory and prints one JSON snapshot at
startup and another at completion.
The existing claim-run ownership boundary owns the Unix process group or
Windows Job Object; cancellation stops the whole tree before confirming it.
The command has null stdin. Stdout and stderr enter separate feed streams
through a bounded channel and capped line buffers. The leader's exit also
stops remaining descendants before draining output. Drain is bounded at two
seconds; a read error or incomplete drain sets `outcome.refs.feed_incomplete`.
The producer takes its lease before spawning, then attaches the actual child's
journal identity once under that lease; replacement and stale-owner attachment
are refused. It renews its lease while running. The CLI exits successfully only
for a successful command; failed launches, command failure and cancellation
return a nonzero exit status.
Outcome refs contain the exit code when available, never command arguments
or captured output. Specialized test parsers remain HS2-YD292M.
**Retry (HS2-TF6AZT).** `job retry <id> [--checkout <checkout>]` checks the
producer's declared capability and terminal state before starting work. An owned
command opts in with `job run --retryable ...`; ordinary commands do not retain a
replay recipe and refuse retry. Opt-in stores versioned argv and the absolute
invoking directory in owner-only `command-retry.json`, outside public snapshots,
feeds, and ticket outcomes. Limits are 128 arguments, 32 KiB argument bytes and
64 KiB encoded recipe. Environment variables are never saved: retry uses the
current caller's environment and the original directory. Programs and directory
contents may have changed since the original run. Arguments can contain sensitive
values, so opt in only when retaining them locally is appropriate.

Owned retry creates a new linked Job and runs it in the foreground through the
same process-tree ownership, capture, cancellation and journal boundary. The
original outcome and lease remain immutable; late messages cannot affect the new
Job. Each explicit owned retry is a separate invocation, including concurrent or
repeated requests. A missing or incompatible recipe refuses before Job creation;
a launch failure finishes the new Job as failed. Legacy Jobs, reported producers
and unknown kinds have no inferred executable restart contract.

For supported CI watches, retry means rewatch after failure or cancellation,
never dispatch an external workflow. It retains the ticket, cancellation policy
and judged run floor (§33.9), and starts the shared monitor. Repeated requests
reuse an existing active or successful newer watch. A newer failed/cancelled
verdict must be retried by its own id. Retry ancestry distinguishes predecessors
even when Jobs share a timestamp; an unrelated same-time verdict refuses rather
than guessing ULID creation order. A malformed ancestry cycle also refuses.
Active, successful and lost watches cannot be directly retried; lost watches
reattach through the monitor.

## 33.14 Hosting-server REST and change stream (HS2-WPFWS8)

Jobs are read from the machine hosting their checkout. The authenticated routes
under `/checkouts/{reference}/jobs` provide list, `/{id}` get, `/{id}/feed`
read, and POST `/{id}/cancel`, `/{id}/stop-watching` (HS2-R31A38) and `/{id}/dismiss`. Read-only remote devices can
read; writes require a read-write session and the existing browser CSRF checks.
Revocation applies to feed reads as well as other requests. Jobs are not copied
between machines or ticket providers.

List returns the checkout id, server epoch, change cursor, derived Job snapshots,
and unreadable record ids. Get returns the same snapshot, including liveness,
weighted progress and ETA. List and get reconcile expired leases using fresh
process-journal evidence; a journal read failure never infers ownership from a
PID. Feed reads accept `after` (default zero) and `limit` (default 200, range
1–1000), returning the retained cursor page and any compaction gap.

One native watcher observes the hosting home's `jobs` and `processes` directories.
It compares checkout/Job revisions and derived liveness, publishing `jobs_changed` invalidations on the
existing replay ring. The event's `store` is the checkout id; `id` and `slug` are
empty. Events contain no feed text or private cancellation control. A client
refreshes the relevant snapshot/feed on a change, using WebSocket replay or
genuine long polling when disconnected. The list cursor is captured before the
snapshot read, so replay may overlap it but cannot skip a concurrent write.
A changed server epoch requires a fresh snapshot. No idle network poll is added.

The watcher canonicalizes its registered path, rescans at native readiness and
refused starts, retries through the shared watcher's bounded backoff, suppresses
duplicate snapshots, and stops publishing during server shutdown. Snapshot
requests also reconcile a delayed native delivery. A write the server makes itself
(an HTTP or MCP report, a cancellation, a dismissal, the GitHub Actions watch Job a
CI status report starts or renews, HS2-H36QPS) runs the same change scan as
soon as it is stored, so its invalidation never waits on the platform file-event
service, which a loaded `fseventsd` can hold back for seconds (HS2-EYWD98).
The watch proves its stream before trusting it (HS2-8DMEHP, the HS2-HQJTR6
contract): readiness waits until a probe written into the watched `jobs`
directory is delivered. Until then, and again after a refused start, the
deadline worker re-reads the Jobs and wakes the remote-change registry reload
every second (local files only, no network request). A stream that macOS
accepted but held back under load for minutes therefore delays a Job or
registry change by at most that re-check.

HS2-MY5648 adds one hosting-side deadline worker. It wakes at lease expiry,
unknown-owner grace expiry, and terminal retention deadlines using the same
store policy as reconciliation. Expiry emits an invalidation even when only
derived liveness changed. Each pass reads fresh exact process-journal evidence;
journal failure means unknown ownership, never PID inference. Native journal
writes can confirm an expired owner ended before its grace deadline. Renewal and
watch reattachment replace obsolete deadlines. Busy checkout locks are retried
locally without blocking another producer or shutdown. Each change scan reads a
checkout's revision and Jobs under that same non-blocking lock. A checkout a producer
is writing keeps its previous view until the retry 100 ms later in real time, not
store-clock time, so a create, which saves the Job before it bumps the revision,
emits one change rather than a half-written view first (HS2-AMF5B5). A storage
read error replaces a pending busy retry with the 30-second storage-error backoff
(HS2-2458DE). With neither a pending retry nor a deadline, the worker waits for a
wake. While waiting for a store-clock deadline, a bounded clock-only recheck
accommodates wall-clock changes and wake. It issues no network requests.

Private producer-control and retry-recipe staging uses `.private-job-` files
(HS2-2PZ38N). These writers do not hold the core snapshot lock, so reconciliation
must not treat them as abandoned `.tmp` snapshots. Whole-Job retention removes
abandoned private staging along with the Job; private arguments and hooks remain
outside public snapshots and events.

Cancellation respects the producer capability. Reported Jobs execute their
registered private hook through the same bounded, serialized control used by the
CLI; an uncertain prior attempt is never replayed. Owned Jobs receive a durable
cancel request for their owning producer. Watch Jobs reuse the shared detached
monitor startup. Dismissal removes only terminal Jobs. Error responses use fixed
codes and messages without exposing local control paths or hook arguments.

## 33.15 MCP reporting and inspection (HS2-B2PAVJ)

The shim exposes `hotsheet_job_start`, `hotsheet_job_step`,
`hotsheet_job_progress`, `hotsheet_job_feed`, `hotsheet_job_finish`,
`hotsheet_job_list`, `hotsheet_job_get`, `hotsheet_job_cancel`, and
`hotsheet_job_stop_watching` (HS2-R31A38). Each targets
an explicit checkout id, alias or path, or the launched checkout default.
Serverless calls use that checkout's machine-local JobStore; an HTTP-backed shim
calls the hosting server and never falls back to the caller's machine.

Start requires `title` and `job_key`, optionally the spawning ticket's qualified
`{connection_id, native_id}`. It creates a reported Job and returns
`producer_token: {owner, generation}`. Step, progress, feed and finish require
that token; step/progress/feed optionally carry a strictly increasing
`report_seq`. The store rejects stale generations, stale report sequences and
reports after completion. Step accepts one flat step with optional parent;
progress preserves omitted total/unit and supports `clear_total`. Feed accepts
up to 1 MiB of text, split into bounded lines and appended in one atomic write
(HS2-3HV327), and `out`, `err` or `info` stream.
Finish accepts succeeded, failed or cancellation confirmation and an optional
summary. Summaries and feed must not copy customer content.

List returns snapshots and unreadable records. Serverless lists have no server
replay cursor or epoch. Get optionally accepts `after` plus `limit` (1–1000) and
then returns `{job, feed}` with retention-gap information. Cancel uses the same
capability-aware private hook/owned request/shared monitor workflow as REST.

Start may register an informational hosting-machine `pid`, an existing unended
hosting-machine `launch_id`, and a private `cancel_hook` argv. The hook executes
in the hosting checkout, with a 1–300 second bound (default 30), and must succeed
only when cancellation is confirmed. No hook means no cancellation capability.
Hook arguments are not returned in Job snapshots or errors. This is explicit
command registration by a caller with write authority, not PID-based ownership.

`POST /checkouts/{reference}/jobs/report` accepts the typed `start`, `step`,
`progress`, `feed` and `finish` actions behind the server's existing write,
revocation and browser CSRF checks. It and serverless MCP share the same reporting
workflow. CLI and MCP use the same atomic store operations and private control
format. These tools report work; they do not add a second CI monitor or launch a
specialized test runner.

## 33.16 Test-runner Job kinds (HS2-YD292M)

`job run --kind check|nextest|vitest|playwright` keeps the owned command's process
tree, cancellation, bounded feed and optional `--retryable` recipe. Bundled data
manifests in `plugins/shared/job-kinds/<kind>/manifest.toml` declare the owned family,
versioned parser, job-key prefix and capabilities. Unknown kinds refuse before
launch; manifests cannot introduce executable plugin code. Retry retains the kind
and key but starts a fresh parser and producer. Ordinary `job run` is unchanged.

The version-one progress reporter emits one `HOTSHEET_JOB_V1` JSON snapshot per
suite change. Suite ids are stable hashes, sequence numbers reject duplicate/late
snapshots, and suite labels show pass/fail/skip counts. Counts are bounded at one
million, with at most 512 suites and 65,536 nextest case identities. Valid protocol
records become steps and aggregate latest counts; unrelated or malformed output
remains in the bounded feed. Reporters never copy raw diagnostics into metadata.
An actual process exit or cancellation determines the Job outcome; missing
reporter completion events do not fabricate completed steps.

From a checkout with a rebuilt CLI, `scripts/check.sh --job` applies the same gate
options and policy as an ordinary invocation, then launches one owned Job. The
key is `check.sh@<hash>` of the ordered selected check identities, independent of
the tree, ticket and timing values. The child must reproduce that plan key before
running checks. Planned checks appear immediately; reused and successful checks
complete, failed checks fail, and budget-deferred checks are skipped. Receipt
timing estimates supply ETA only when every selected check has an estimate;
otherwise the Job core's comparable-run history may provide it. This does not
change receipt validity or turn deferred CI work into passed tests. `HOTSHEET_CLI`
may select the CLI; otherwise the checkout's debug binary or PATH is used.

For the JavaScript runners, select the matching reporter explicitly (paths below
are relative to `clients/web`):

```sh
hotsheet-cli job run --kind vitest --title 'Unit tests' -- \
  npx vitest run --reporter=../../scripts/job-vitest-reporter.mjs
hotsheet-cli job run --kind playwright --title 'Browser tests' -- \
  npx playwright test --reporter=../../scripts/job-playwright-reporter.mjs
```

Vitest module snapshots use its public reporter callbacks. Playwright groups cases
by project/file; retry results replace earlier attempts and unobserved cases do not
pass. Both reporters emit bounded records without a subprocess per test.

Nextest uses its experimental version-pinned JSON-plus stream:

```sh
NEXTEST_EXPERIMENTAL_LIBTEST_JSON=1 hotsheet-cli job run \
  --kind nextest --title 'Rust tests' -- cargo nextest run \
  --message-format libtest-json-plus --message-format-version 0.1
```

The adapter deduplicates case identities rather than summing repeated suite
summaries. Repeated suite starts retain progress; terminal case updates replace
prior attempts. A process exit finalizes the observed suites. Native runner
format changes require an adapter update; unsupported or malformed lines stay
ordinary feed, with no invented progress. See the upstream
[nextest JSON format contract](https://nexte.st/docs/machine-readable/libtest-json/).

## 33.17 Ticket result summaries as shipped (HS2-BDH12X)

A finished Job that links a ticket leaves one short **result note** on that ticket. It
is the durable record of the Job; the Job, its feed and steps stay local and expire.

**What is recorded.** Only identifiers, a fixed outcome, counts and timings: the Job id,
its producer kind and family, the final status (`succeeded`, `failed`, `cancelled`,
`lost`), the duration from start to finish, step counts by status (open steps are
already closed, so a record written since HS2-SHB5Q0 counts none as `unfinished`), a
numeric CI run id
for a watch Job, and the Job it retried. Never the title, feed lines, step labels,
outcome text, refs other than a numeric watch run id, arguments, URLs or paths.

**Capture.** When a linked Job reaches a final status the store queues the summary under
`${HOTSHEET_HOME}/job-results/<checkout-component>/<job-id>.json` (owner-only on Unix). It is
queued again, if missing, before dismissal, retention expiry and cap eviction, so a
removed Job never loses an undelivered result. A lost **watch** Job is queued only when
it is discarded, because a monitor may still reattach it; a reattached watch reports its
actual outcome. A retried Job is a new Job and gets its own note. The queue holds at most
256 results per checkout; at the cap a new result is not queued, and a capture never
fails a Job write or blocks retention.

**Delivery.** One deliverer per checkout at a time (a separate lock file; the Job
mutation lock is never held across a source write). The note is a regular note whose id
is the Job id, routed by the exact `(connection_id, native_id)` through the source that
the Job's checkout links under that connection id. A repeat finds the existing note and
writes nothing, so a crash between the write and the acknowledgement cannot duplicate
it. After a write the Job directory records the delivery before the queue record is
removed. Outcomes use fixed codes:

| Code             | Meaning                               | Result        |
| ---------------- | ------------------------------------- | ------------- |
| `unlinked`       | checkout or source link is gone       | stays pending |
| `unavailable`    | source cannot be opened or written    | stays pending |
| `disabled`       | source connection is disabled         | stays pending |
| `unsupported`    | source cannot take notes              | stays pending |
| `ticket_missing` | ticket no longer exists in its source | dropped       |
| `corrupt`        | damaged queue record                  | dropped       |

**External providers (HS2-GM3FJJ).** GitHub Issues, Jira, GitLab and installed ticket
sources receive the same note as an ordinary comment through the provider-neutral note
operation of the connection the checkout links under that connection id. The Job id is
the note's generated id, so the comment ends with the provider's
`<!-- hotsheet-note-id:<job-id> -->` marker; a repeat scans the comments for that marker
and posts nothing. The pending queue and acknowledgement are the outbox: no second
write-behind queue is involved. The configured connection must still match the link's
id, provider and locator (`unlinked` otherwise). A disabled connection is refused before
any credential lookup or request. A source whose `notes` capability is off reports
`unsupported` without a request. A provider 404, or an id the provider cannot represent,
reads as `ticket_missing`. Authentication failures, rate limits, conflicts and transport
errors are `unavailable`. Provider messages never enter the report or logs. A connection
that fails is not tried again in the same pass, so an unreachable provider costs one
attempt per pass rather than one per pending result. The headless
CLI, monitor and serverless MCP open the connection from the machine provider catalog and
key registry: the approved packaged ticket-source plugin when one is trusted, otherwise the
native client. An installed source is opened through its checkout-scoped read with its
package approval. A running server uses its own provider resolution and its supervised
plugin runtime (HS2-5P32MR, HS2-GGZB37), never a plugin host of its own.

**Who delivers.** Headless, `hotsheet-cli job finish`, `cancel`, `dismiss`, `run`, `list`
and `show` deliver after the command, a serverless MCP report delivers after it is
recorded, and the watch monitor delivers on each step.
`hotsheet-cli job results [--checkout <ref>]` recovers interrupted captures, delivers, and
prints one JSON row per checkout (`delivered`, `pending`, `dropped`, `busy`). A running
server recovers and delivers at startup, then on each `jobs_changed` event; a checkout
whose results stay pending is retried with a backoff from 30 seconds doubling to 30
minutes, and nothing is retried while nothing is pending.

## 33.18 Configured program commands as transient Jobs (HS2-YT619Z)

A program command uses the same owned-process producer as `hotsheet-cli job run`
(§33.13), with the saved exact argv and command working directory. Every explicit start
creates a Job of family `owned`, kind `project-command`. The stable key is
`project-command:` plus SHA-256 of the full UTF-8 configured id, and the checkout identity
provides its project scope. The server returns the derived key in program command
definitions and ignores it on settings writes. A Job shows the configured title, bounded
and made single-line for the existing Job limit. It declares cancellation, with no
implicit retry recipe. Pressing the command again for a new run creates a separate Job.

The producer acquires and renews the existing lease, journals its owned process tree,
keeps stdout/stderr in the standard 256 KiB feed and records the actual exit code when
available. It stops the tree on cancellation or leader exit and bounds stream drain to
two seconds. An incomplete feed carries `outcome.refs.feed_incomplete`. A queued cancel
never starts the command. A server-owned active producer blocks safe restart; graceful
shutdown cancels its own producers and allows their terminal outcomes and journals to
settle. While a checkout Job lock is contended, an interrupted producer stops its
owned process tree before waiting to record cancellation. If that interrupts feed
capture, the outcome records `feed_incomplete`. Unexpected interruption uses the
shared lost-lease reconciliation. Failure and
loss publish `job.failed`; normal success and cancellation raise no outcome notification
for this kind. Other Job kinds retain their own notification rules.

Use the shared Jobs resource/Inspector and normal bounded retention, including the
Inspector's 100-line output tail. The sidebar derives program state from its stable Job
key. Program runs do not also enter the old command-run list. Shell and AI launch records
and the headless direct shell/AI runner keep their existing bounded in-memory history.
The program receipt is a `JobView`; legacy direct runs and launches are `CommandRun`.
The checkout-scoped compatibility get/cancel routes accept either id kind, while only
program Jobs use the normal Jobs feed. See [04](04-core-server-cli.md) §4.3/4.7.

A normal sidebar or context-free headless program run has `ticket: null` and is transient.
An actual ticket-spawned program invocation can supply the qualified ticket through
`commands run ... --ticket <connection_id:native_id>` or the scoped REST body. The
qualifier is verified against the checkout and canonical native record. There is no
selection-derived linkage. Its summary is captured and delivered exactly as in §33.17;
there is no durable copy of stdout/stderr or arguments in the spawning ticket. Existing
AI session-start and automation launch paths remain AI actions, with their own launch
history. External-provider result delivery remains HS2-GM3FJJ.
