# 38. Milestones and major features

Status: **Partial.** The design carries the signed-off answers (HS2-8T71YW). Shipped: the
milestone registry itself, its Git publication, and its create, list, show, edit, close and
reopen surfaces (HS2-9PYNCN; §38.2, §38.6 rows marked shipped); the project `time_zone` setting, its
validation, CLI and HTTP surfaces, the Project Settings → General Time Zone select and the pure
deadline helpers of §38.3 (HS2-SZF152, `hotsheet_ticketing::project_time_zone`); for the
Git provider, the ticket `milestone` link and `due_on`, the index columns and filters, the
`milestones`/`due_dates` capabilities, the roll-up of §38.4, Delete Milestone… and Move Open
Tickets to…, search terms, live change events, and every CLI, MCP and HTTP surface of §38.6
(HS2-A820C1). Both per-step orchestration prerequisite rules and their inspector
explanations are available (§38.8, HS2-2CR7H3). The remaining client surfaces, external provider support
and due-date scheduling are tracked in §38.11. The maintainer answered every design question on HS2-8T71YW (notes "Maintainer answers" and
"Maintainer answers, part 2"); this document records those answers and drops the
alternatives that were not chosen. Implementation is split in §38.11.

From investigation HS2-7147P8. Branch association stays HS2-6E0H3X; the orchestration
consumers are HS2-2CR7H3 (milestone prerequisite) and HS2-QY5YRN (due dates in scheduler
scoring).

## 38.1 Purpose

A milestone answers three questions about a release or a large feature without anyone
keeping a second status:

| Question                       | Answered by                                                            |
| ------------------------------ | ---------------------------------------------------------------------- |
| How much is done?              | Status counts and percent finished of the linked tickets               |
| Where is the risk?             | Blocked, stale, low-confidence and red-gate tickets; the due date      |
| Where is clarity missing?      | Open FEEDBACK NEEDED requests and open tickets with empty details      |
| What should I take next in it? | The ticket list filtered to the milestone, Up Next and unblocked first |

Everything shown is **derived** from the linked tickets when it is read. A milestone
stores only its own identity, title, description, due date and open or closed state.

Non-goals: estimates and weighted progress (story points, hours), burndown history,
Gantt scheduling, nested milestones (§38.2), syncing with a tracker's own milestones,
fixVersions or epics (§38.5), enforcing a branching strategy (HS2-6E0H3X observes
branches), and cross-project roll-ups (Workspace Grid aggregation is HS2-42B2FD).

## 38.2 Model

### Milestone registry

**Shipped (HS2-9PYNCN)**: `hotsheet_ticketing::milestones` (format, lock, titles, duplicate
flag, close and reopen, conflicted state, `.gitignore` line). **Shipped (HS2-A820C1)**: Delete
Milestone… on every surface (`milestone_project::delete_milestone` clears members first),
and the `unknown` state with `named: false` for ids the registry does not name.

Milestones belong to the **project**, not to a ticket source, exactly like ticket groups
([35](35-ticket-groups.md) §35.1, [02](02-ticket-storage.md) §2.7.1). The code checkout keeps
one committed file per milestone:

```text
<checkout>/.hotsheet2/milestones/<id>.json
```

The shared Settings order is stored separately in `.hotsheet2/milestones/order.json`. Git
publishes it with the milestone registry. Entries without an explicit rank follow the canonical
registry order after ranked entries. The order can include closed milestones. Pins are
personal for the selected checkout and the authenticated requester. They are absent from
the Git registry and the shared replay stream (HS2-P6Y5BN).

```json
{
  "title": "Toolchain 2.0",
  "description": "Ship the new build toolchain to every package.",
  "due_on": "2026-12-04",
  "integration_branch": "release/toolchain-2",
  "state": "closed",
  "closed_reason": "completed",
  "closed_at": "2026-12-03T17:20:00Z"
}
```

| Key                  | Type                         | Rules                                                                                         |
| -------------------- | ---------------------------- | --------------------------------------------------------------------------------------------- |
| (file name)          | milestone id                 | Ten uppercase Crockford base32 characters, random, the group id shape (`7K3M9P2QXA`)          |
| `title`              | string                       | Required. Trimmed, inner whitespace collapsed, 1 to 120 characters, single line               |
| `description`        | Markdown string              | Optional; omitted when empty                                                                  |
| `due_on`             | `YYYY-MM-DD`                 | Optional calendar date; its instant is §38.3                                                  |
| `integration_branch` | Git branch name              | Optional, case sensitive and may name a branch that has yet to be created (§38.6, HS2-6E0H3X) |
| `state`              | `open` or `closed`           | Required; a new milestone is `open`                                                           |
| `closed_reason`      | `completed` or `not_planned` | Present only while `closed`; Close Milestone… defaults to `completed`                         |
| `closed_at`          | RFC 3339 UTC                 | Present only while `closed`; set by the close, removed by a reopen                            |

- **Writing.** The file is written atomically, pretty-printed with two-space indentation,
  keys in the order above, one key per line, and a trailing newline, so a diff shows exactly
  the field that changed. Unknown keys are kept verbatim on rewrite (docs/19 §19.2).
- **Lock.** A machine-local `.hotsheet2/milestones.lock` serializes registry writes on one
  machine (create, edit, close, reopen, delete), as `groups.lock` does.
- **Titles** are unique within a project without regard to case or whitespace, like group
  names. Creating or renaming onto another milestone's title is refused
  (`milestone_title_taken`). Two clones that each create the same title leave two ids; both
  are listed and flagged `duplicate` until one is deleted or its members are moved (§38.4).
- **Ignore rule.** The managed `.gitignore` block ([04](04-core-server-cli.md) §4.7.0) gains
  `!/.hotsheet2/milestones/`, so the files are committed while the rest of `.hotsheet2/`
  stays ignored.
- **Nothing is deleted automatically.** A milestone with no members stays listed (it is the
  milestone's own record, unlike an empty group). Only **Delete Milestone…** removes a file
  (§38.6), and it first clears the link from every member.

### Publishing and sync

**Shipped (HS2-9PYNCN)**: `groups::git_sync` takes a `RegistryKind`, so both registries
share one committer, push check, waiting states and lock rules. Each has its own
machine-local status file (`.hotsheet2/milestones-sync.json` for milestones), reported as
`registry_sync` by the milestone list. A group commit and a milestone commit count as
registry-only together, so neither blocks the other's push. The server's sync pass commits and
pushes the milestone registry after the group pass fetched. The group registry's remote
overlay has no milestone counterpart: a pulled milestone file is read when the user's pull
brings it, and the checkout watcher announces it. When a recorded publication state changes,
the server emits one replayable `milestone_registry_sync` event (HS2-BXKWB4). The event uses
the checkout id as `store` and `id`, and the new state or `none` as `slug`.
Settings → Milestones rereads its listing on that event and warns while publication is blocked
or failed. The warning clears when the source reports another state.

Registry writes are committed and pushed by Hot Sheet the same way as the group registry
(docs/35 §35.7), sharing its machinery:

- Every write (app, server, CLI or MCP) is committed in the checkout with
  `git commit --only` naming the changed `.hotsheet2/milestones/*.json` files, under the
  per-repository Git transaction lock. Messages: `Create milestone Toolchain 2.0`,
  `Close milestone 7K3M9P2QXA`, `Set due date of milestone 7K3M9P2QXA to 2026-12-04`. The
  server coalesces a burst into one commit (`Create milestone Alpha (+2 more)`); CLI and MCP
  commit as each write returns.
- The push, the waiting states (mid merge or rebase, detached `HEAD`, no upstream, behind,
  other unpublished commits, `HOTSHEET_NO_AUTOCOMMIT`), lock retries and hook refusals are
  the group registry's rules unchanged. A write never fails because of Git.
- One file per milestone means two clones that create different milestones, or edit
  different milestones, merge without a conflict.

### Concurrent edits of one milestone

Two clones that change the **same** milestone file before syncing can produce an ordinary
Git conflict in the code checkout, because the registry lives there and has no Hot Sheet
merge driver. Hot Sheet never picks a side:

- A file that holds conflict markers, or does not parse, reads as `state: conflicted`. The
  milestone stays listed under its id with a **Conflicted** badge, its members keep their
  links, and its roll-up is still computed. Every write to it is refused with
  `milestone_registry_conflict` naming the file.
- The person resolves the file with Git, as for any other conflict in their checkout. When
  the conflict comes from Hot Sheet's own pull of a registry commit, the sync status names
  the file, as for any sync failure.
- An orchestration prerequisite on a conflicted milestone is `stale`, never satisfied
  (§38.8).

A semantic merge driver for registry files is not part of v1: registry edits are rare and
small. If conflicts prove common, a driver is a follow-up, not a format change.

### Ids on tickets

**Shipped for Markdown/Git (HS2-A820C1)**: the `milestone` key, its resolution, unknown ids,
the merge, copy and move ([02](02-ticket-storage.md) §2.7.2, [17](17-ticket-file-format.md)
§17.4). The external label is HS2-6BKPP6.

A ticket names **at most one** milestone by its registry id:

- **Markdown/Git tickets** carry an optional `milestone` frontmatter key holding the id
  (`milestone: 7K3M9P2QXA`), omitted when unset.
- **GitHub, GitLab and Jira tickets** carry a provider-owned label `hs-milestone:<id>`
  (§38.5). This is how Hot Sheet already keeps state a tracker has no field for: GitHub's
  `status:` and `up-next` labels, Jira's `hotsheet-trash` label, and the `hs-group:<id>`
  label groups use (HS2-9KZSD4, shipped behind a per-connection setting on HS2-PQ4A2C,
  [16](16-external-sync-interface.md)). The adapter
  writes and reads the label itself and never surfaces it as a tag.

Rules for the link, whatever the source:

- **One namespace per project.** Every source a checkout links, Git or external, resolves
  ids through that checkout's registry, so one milestone can gather tickets from several
  sources.
- **Unknown ids.** An id the project's registry does not name (a store shared with another
  project, a registry not yet pulled, a deleted milestone) is kept, never dropped. It is
  listed as `Milestone <id>` (`named: false`, `state: unknown`) with its members until a
  person relinks or clears them. Ids are random, so a placeholder is resolved by pulling the
  registry or by relinking, never by creating a milestone with that id.
- **Stores without a project.** A store addressed without its checkout (the default-store
  and `/stores` routes, `hotsheet-cli -C <store>` outside a linked checkout) has no
  registry. It lists ids under placeholders, accepts ids only, and refuses create, edit,
  close and delete with `milestone_registry_required`.
- **No nesting** (maintainer answer). A milestone is not a ticket and has no `milestone`
  key; the registry format has no parent field. Nesting could be added later as an
  optional key without a format break.
- **Not a content edit.** Setting or clearing a ticket's milestone does not change
  `updated_at` (as for `group`, Up Next and priority).
- **Merge of clones.** On Git tickets `milestone` is a last-writer-wins scalar in the
  semantic merge, like `group`: the side with the newer `updated_at` wins and the ticket
  ends in exactly one milestone.
- **Copy and move.** A same-provider copy or move carries the id. A cross-provider copy or
  move carries it only to a destination with the `milestones` capability and otherwise
  drops it and names the drop in the operation result (docs/16 §16.4).
- **Registry edits touch no ticket.** Renaming, re-dating, closing or reopening a milestone
  is one registry write; only Delete Milestone… and Move Open Tickets to… rewrite members.

## 38.3 Due dates and the project time zone

### Due dates

**Shipped for Markdown/Git (HS2-A820C1)**: ticket `due_on`, the effective due
(`milestone_rollup::effective_due_on`), and the `due_before` / `due:` / `is:overdue` reads.

- A milestone's date is its registry `due_on`.
- Every ticket may also carry its own optional `due_on` (`YYYY-MM-DD`): a Git frontmatter key,
  GitLab's issue `due_date`, Jira's `duedate`. GitHub issues have no due date field, so
  GitHub reports `due_dates: false` (§38.5). These are the tracker's own ticket fields, not
  milestone data.
- A ticket's **effective due** is the earlier of its own `due_on` and its milestone's
  `due_on` while that milestone is open. That is what the scheduler scores (§38.8), what the
  `due:` search token reads, and what `overdue` checks.
- Changing a ticket's `due_on` does not change `updated_at`.

### Project time zone setting

| Setting     | Scope                                                                | Value                                        | Default |
| ----------- | -------------------------------------------------------------------- | -------------------------------------------- | ------- |
| `time_zone` | Shared (`.hotsheet2/settings.json`, committed with the code project) | An IANA zone name (`Europe/Berlin`) or `UTC` | `UTC`   |

- **Shared only.** The value must be identical for every clone, so only the shared scope is
  read. `settings set time_zone … --scope local` and a global value are refused
  (`time_zone_shared_only`); a value already present in another scope is ignored.
- **Default.** Unset means `UTC`, so an unconfigured project behaves the same on every
  machine. The default is never taken from the device's zone.
- **Validation.** Writes accept only a zone the bundled time-zone database names (or `UTC`)
  and refuse anything else with `invalid_time_zone`. A hand-edited unknown name reads as
  `UTC`, and the project's settings diagnostics name the bad value. The bundled database is
  jiff's embedded copy of the IANA database, compiled into every binary; validation, the
  zone list and deadline conversion never read the host's zoneinfo, so a host without
  `tzdata` or with another tzdata release gets the same answers (HS2-N90CTK).
- **Edited in** Project Settings → General as **Time Zone**: a select of every zone, the
  same control as the notifier quiet-hours zone ([32](32-notifier-plugins.md)), labeled with
  the zone name and its current offset, defaulting to "UTC". Headless:
  `hotsheet-cli settings set time_zone Europe/Berlin` (shared is the default scope) and the
  checkout-scoped settings route `GET`/`PUT /checkouts/{ref}/time-zone-settings` (HS2-SZF152). A
  hand-edited unknown name is named by `settings get time_zone` (stderr), the route's
  `invalid_value` and `diagnostic`, and the select's error text. `milestones --json` and MCP `hotsheet_milestones` `list`
  report the zone in effect. An open General region follows effective-zone changes from other clients,
  the standalone CLI, or a Git update through the checkout's replayable milestone change feed (HS2-S39PG2).
- **Not retroactive.** Changing the zone changes no stored date; every deadline instant is
  recomputed when next read.

### Deadline instant

A date-only due date `D` means **the end of day `D` in the project time zone**: the
deadline instant is the start of day `D + 1` in that zone, minus one millisecond. It is
computed through the zone database, so a day with a daylight-saving change is 23 or 25 hours
long and still ends at local midnight.

- **Overdue** when `now` is after the deadline instant of the effective due.
- **"Due within N days"** compares deadline instants, not calendar dates.
- **Scheduling** uses the deadline instant as `WorkItem.due_at_ms` (§38.8).
- **Helpers** (HS2-SZF152, `hotsheet_ticketing::project_time_zone`): `deadline_instant_ms`,
  `is_overdue`, `is_due_within` (not overdue and at most N × 24 hours away), and
  `due_day_offset` (calendar days from today in the zone: 0 today, 1 tomorrow, negative overdue).
  A date at the end of the supported range saturates rather than failing.
- **Display** stays a date ("Due Fri, Dec 4"). Relative words ("today", "tomorrow",
  "3 days overdue") are computed in the project time zone, so every viewer of a project
  reads the same word whatever their device zone.

## 38.4 Progress, risk and clarity

**Shipped (HS2-A820C1)**: `hotsheet_ticketing::milestone_rollup::milestone_rollup`, served by
every list and show, and by the close response's `open_members`. HS2-G07KZX makes the thresholds shared project
settings. HS2-DXZRHA reads typed gate records through reviewed orchestration bindings.
It uses the latest local run for each source-qualified member. Any standing CI, deployment,
or review failure on that run adds `red_gate`. A run on another machine whose target is a
checkout served here reaches the roll-up as a typed verdict that machine pushes (HS2-K8AJBK,
docs/26 "Pushing gate verdicts to a remote target"); it is ordered with local runs by when
its run started, expires unless renewed, and wakes the checkout's milestone readers.
Tickets closed as `works_as_designed` count as dropped.

One pure function computes the roll-up, `milestone_rollup(milestone, tickets, now,
time_zone, thresholds)` in `hotsheet-ticketing`, so CLI, MCP, HTTP and the orchestrator
agree.

**Members** are the tickets that name the milestone's id, across every source the reading
checkout links. Trash, `moved` tombstones (their destination counts instead) and tickets
closed as `not_planned`, `duplicate` or `obsolete` are **excluded** and counted separately
as `dropped`. A member in a source that cannot be read right now is counted as
`unavailable` and named, never silently dropped. This includes a linked store the CLI cannot
open, which it names by connection id (HS2-KAG7HJ). While any member source is unavailable,
Delete Milestone… and Move Open Tickets to… refuse before writing anything
(`milestone_sources_unavailable`), so a rewrite is never half-applied.

**Progress** counts members by bucket: `not_started` (not started and backlog), `started`
(with `final_testing` shown apart as `awaiting_ci`), `finished` (completed, verified,
archived as completed). `percent = finished / members`, an integer floor; 0 members reads
"No tickets" and no percent. Counts only: no weights.

**Signals.** Each is a list of `{ ticket, code, detail }`; thresholds are project settings.

| Kind    | Code              | Holds for a member when                                                                           |
| ------- | ----------------- | ------------------------------------------------------------------------------------------------- |
| Risk    | `blocked`         | Open, and an unfinished `blocked_by` ticket or a `blocked_reason`                                 |
| Risk    | `stale`           | Started, no live claim, and no update for `stale_hours` (default 48)                              |
| Risk    | `low_confidence`  | Finished, and `latest_confidence` below `confidence_floor` (default 70)                           |
| Risk    | `red_gate`        | Its latest orchestration run's gates rolled up `failed` (docs/26 §26.13); never parsed from notes |
| Risk    | `overdue`         | Open, and its effective due is past (§38.3)                                                       |
| Clarity | `feedback_needed` | It has an open FEEDBACK NEEDED request                                                            |
| Clarity | `no_details`      | Open, and its body is empty                                                                       |

Set `milestone_rollup_thresholds` in shared project settings to override any of
`stale_hours`, `confidence_floor`, `due_soon_days`, or `due_soon_percent`.
Omitted fields use the defaults (48, 70, 7, and 80). Hours and days accept nonnegative
whole numbers. Confidence and progress accept whole percentages from 0 to 100.
Set the object with `hotsheet-cli settings set milestone_rollup_thresholds '{"stale_hours":24}'`
or by writing `{"scope":"shared","value":{"stale_hours":24}}` to
`PUT /checkouts/{ref}/settings/milestone_rollup_thresholds`. A malformed shared setting
falls back to the built-in thresholds when calculating roll-ups.

An open Milestones workspace refreshes its roll-ups when the effective thresholds change
(HS2-ZAF8AV). Hosted writes, standalone CLI writes, and Git updates to shared settings
all use the checkout-scoped `milestones_changed` replay event. The server compares the
normalized thresholds and the time zone together, so a change to both in one file write
refreshes the workspace once. Equivalent settings and repeated resets leave it alone.
Local folder checkouts also observe the shared settings file. Reopening a folder after
Git initialization enables repository and registry notifications without replaying
settings changes the server has already observed.

On Windows, the folder settings monitor uses one recursive root watch so an active
watch of the `.hotsheet2` descendant cannot prevent the checkout directory from moving
(HS2-X7GSRS). Other platforms register a nonrecursive root watch and a nonrecursive
settings-directory watch when that directory exists, rearming the latter when its
directory is created, replaced, or removed. Folder
monitors observe settings file creation, replacement, removal, and recreation, filter
deliveries to the shared settings file or its directory (and platform rescan notices),
and perform no idle reads while the watcher is live. While registration starts or
recovers, the local settings comparison bridges unreported changes.

A milestone is not a ticket, so it has no notes or FEEDBACK NEEDED of its own; questions
about a milestone go on one of its tickets.

**Health** is one word derived from the above, never set by hand:

| Health      | When                                                               |
| ----------- | ------------------------------------------------------------------ |
| `done`      | Closed as completed, or every member finished                      |
| `dropped`   | Closed as not planned                                              |
| `off_track` | Open, due date past, with open members                             |
| `at_risk`   | Any risk signal, or due within 7 days with less than 80 % finished |
| `unclear`   | No risk, but a clarity signal                                      |
| `on_track`  | Otherwise (including no due date)                                  |

Closing a milestone with open members is allowed. The response and the UI list the open
members, and the client offers **Move Open Tickets to…** (one atomic write per store, and
one adapter request per external ticket). Nothing moves on its own.

## 38.5 Providers

Milestones live in the Hot Sheet registry for **every** provider: Markdown/Git, GitHub,
GitLab and Jira (maintainer answer). Hot Sheet does not read, create or sync GitHub or
GitLab milestones, Jira fixVersions or Jira epics, and never maps a registry milestone onto
one. A tracker's own milestone, fixVersion and epic fields are left untouched.

Two `ProviderCapabilities` members, each `#[serde(default)]` false:

| Capability   | Means                                                    |
| ------------ | -------------------------------------------------------- |
| `milestones` | Tickets carry, change and are filtered by a milestone id |
| `due_dates`  | Tickets carry and change their own `due_on`              |

Creating, editing, closing and deleting milestones needs no capability: it is a registry
write in the checkout. A ticket write the source cannot hold fails before any request with
`provider connection '<id>' does not support '<capability>'`, as `groups` does; the client
keeps the control in place, disabled, with that reason.

| Provider     | Milestone link on a ticket               | `milestones`      | Ticket `due_on`  | `due_dates`  |
| ------------ | ---------------------------------------- | ----------------- | ---------------- | ------------ |
| Markdown/Git | `milestone` frontmatter key              | yes               | `due_on` key     | yes          |
| GitHub       | Provider-owned label `hs-milestone:<id>` | yes, when shipped | none             | no           |
| GitLab       | Provider-owned label `hs-milestone:<id>` | yes, when shipped | issue `due_date` | when shipped |
| Jira         | Provider-owned label `hs-milestone:<id>` | yes, when shipped | issue `duedate`  | when shipped |

- **Label rules.** At most one `hs-milestone:` label per ticket; a write replaces any existing
  one in the same request. An issue that carries several (edited in the tracker) reads the
  lowest id, reports `multiple_milestones` on the ticket, and the next Hot Sheet write leaves
  exactly one. The label is 23 characters, inside GitHub's 50-character limit, free of
  spaces for Jira, and uses a single colon so GitLab does not treat it as a scoped label. A
  missing repository or project label is created on first use.
- **Filtering.** `milestone:` queries reach the tracker as a label filter where the adapter
  supports label search, and are answered from the index otherwise.
- **Order of delivery.** Git ships first (HS2-A820C1, shipped: Git reports both capabilities;
  GitHub, GitLab and Jira report neither and refuse a write before any request). The external label mapping and ticket
  due dates are their own follow-up (HS2-6BKPP6), sharing the provider-owned label plumbing
  with groups' `hs-group:<id>` (HS2-PQ4A2C, shipped). Until it ships, GitHub, GitLab and Jira report
  `milestones: false` and `due_dates: false`, and their tickets read as having neither.

## 38.6 Surfaces

Milestone lifecycle and ticket operations have CLI, MCP and HTTP parity. Inside a code
checkout the CLI resolves titles through that checkout's registry; elsewhere it takes ids.

Milestone Settings use `GET .../milestone-settings`, `PUT .../milestone-settings/{id}/pin` with
`{pinned}`, and `PATCH .../milestone-settings/order` with `{milestone_id,target_id,placement}` where
`placement` is `before` or `after`. All three return the currently registered milestone
IDs and titles in shared order, plus the authenticated requester's `pinned_ids`. An effective
relative move updates the latest order under the registry lock and announces the shared
change. Repeated pin states and equivalent moves are idempotent.

The equivalent headless command is `milestone settings --project <checkout>`. Append
`pin <id-or-title>`, `unpin <id-or-title>` or
`move <id-or-title> <target> --placement before|after`. These commands use the local
viewer's scope and work on a registered checkout without a linked ticket store.

**Shipped (HS2-9PYNCN)**: create, edit, close and reopen, and list and show with each
milestone's registry fields (no roll-up yet), on all three surfaces. A write returns
`{ milestone, changed }`; `changed: false` means nothing was written or committed. Every
refusal names its code (`milestone_title_taken`, `milestone_not_found`,
`milestone_ambiguous`, `invalid_milestone_title`, `invalid_due_on`,
`invalid_milestone_close_reason`, `milestone_registry_conflict`,
`milestone_registry_required`). The server answers the routes and announces
`milestones_changed` after each write that changed a file; the serverless MCP backend answers
the same routes from the registry. Roll-ups, delete, move-open, ticket links, filters and the
time zone in `list` are HS2-A820C1.

**Shipped (HS2-A820C1)**: every remaining row of the table below. List and show return each
milestone's registry fields plus `rollup` (§38.4), the list adds `time_zone` and the ids
tickets name that the registry does not (`state: unknown`), and create, edit, close and
reopen return `{ milestone, changed, open_members }`. Delete and move-open return
`{ milestone, to?, updated, changed }`. `due_before` (and the CLI `--due-before`) is
inclusive, like the other `*_before` list bounds. Roll-ups read members from the Git sources
of the reading checkout (the server from its indexes, the CLI and the serverless MCP backend
from the stores' files); external sources have no members until HS2-6BKPP6. The web search
field reads the new terms too (HS2-SV5CM3; see below).

| Operation                            | CLI                                                                                        | MCP                                                         | HTTP                                                    |
| ------------------------------------ | ------------------------------------------------------------------------------------------ | ----------------------------------------------------------- | ------------------------------------------------------- |
| Create a milestone                   | `milestone create <title> [--due 2026-12-15] [--description-file <path>]`                  | `hotsheet_milestones` `action: create`                      | `POST /checkouts/{ref}/milestones`                      |
| Edit title, description, due, branch | `milestone edit <id or title> [--title …] [--due … / --clear-due] [--description-file …]`  | `hotsheet_milestones` `action: edit`                        | `PATCH /checkouts/{ref}/milestones/{id}`                |
| Close / reopen                       | `milestone close <id or title> [--reason completed\|not_planned]` / `milestone reopen …`   | `hotsheet_milestones` `action: close` / `reopen`            | `POST .../milestones/{id}/close` / `.../reopen`         |
| Delete                               | `milestone delete <id or title>` (clears every member first)                               | `hotsheet_milestones` `action: delete`                      | `DELETE .../milestones/{id}`                            |
| List milestones with roll-ups        | `milestones [--all] [--json]`                                                              | `hotsheet_milestones` `action: list`                        | `GET /checkouts/{ref}/milestones[?all=true]`            |
| One milestone's roll-up              | `milestone show <id or title> [--json]`                                                    | `hotsheet_milestones` `action: show`                        | `GET /checkouts/{ref}/milestones/{id}`                  |
| Inspect linked code commits          | `milestone commits <id or title> [--cursor …] [--limit …] [--json]`                        | `hotsheet_milestones` `action: commits`                     | `GET .../milestones/{id}/commits`                       |
| Move open members                    | `milestone move-open <from> <to>`                                                          | `hotsheet_milestones` `action: move_open`                   | `POST .../milestones/{id}/move-open`                    |
| Link / unlink a ticket               | `edit <slug> --milestone <id or title>` / `--clear-milestone`                              | `hotsheet_update` `milestone` (id, title or `null`)         | `PATCH .../tickets/{id}` `milestone`                    |
| Create into a milestone              | `new --milestone <id or title>`                                                            | `hotsheet_create` `milestone`                               | `POST .../tickets` `milestone`                          |
| Set / clear a ticket due date        | `edit <slug> --due <date>` / `--clear-due`                                                 | `hotsheet_update` `due_on`                                  | `PATCH .../tickets/{id}` `due_on`                       |
| Filter tickets                       | `ls --milestone <id or title>`, `--has-milestone`, `--no-milestone`, `--due-before <date>` | `hotsheet_query` `milestone`, `has_milestone`, `due_before` | `GET .../tickets?milestone=&has_milestone=&due_before=` |
| Project time zone                    | `settings set time_zone <zone>` / `settings get time_zone`                                 | reported by `hotsheet_milestones` `list`                    | `GET`/`PUT /checkouts/{ref}/time-zone-settings`         |

- Unlike a group name, `edit --milestone <title>` never creates a milestone: an unknown title
  is refused (`milestone_not_found`), because a milestone carries a date and a state a person
  sets deliberately. A duplicated title needs the id.
- `--all` adds closed milestones. All writes are idempotent: closing a closed milestone, or
  setting the milestone a ticket already has, changes nothing and commits nothing.
- Rows of every ticket list carry `milestone` and `due_on` when set.

**Search** (saved views and the search field): `milestone:"Toolchain 2.0"` or
`milestone:7K3M9P2QXA`, `has:milestone`, `due:<2026-12-01`, `due:<=7d`, `is:overdue`.
In the web client (HS2-SV5CM3) each is a chip:

- `milestone:` completes the checkout's named milestone titles from
  `GET /checkouts/{ref}/milestones?all=true`.
- A search without Boolean operators sends `milestone=`, `has_milestone=true` and, for
  `due:<=date` or `due:<date` (the day before), the inclusive `due_before=`.
- Boolean expressions evaluate every `due:` bound and `is:overdue` in the checkout
  (HS2-95HEEQ). Without Boolean operators, the client evaluates day-count and lower
  `due:` bounds and `is:overdue` over the candidate pages. It also evaluates expressions
  locally when an older host refuses them.
- The client computes the effective due from the row's `due_on` and its open or conflicted
  milestone's date. The deadline is the end of that day in the listing's `time_zone`. Without
  the listing a title matches nothing and the zone is UTC, as on the server.

### Milestone focus for AI work (HS2-P3JFZW, HS2-T5E0XX, HS2-6HP49D)

Projects can focus AI work on zero or more open milestone registry IDs. The shared
setting `coordination.focused_milestones` defaults to `[]`, which allows the ordinary
queue. With one or more IDs selected, new AI work can start only on tickets whose
milestone is one of the selected IDs. An unassigned ticket, unknown membership, and
providers without registry membership are excluded. A selected milestone that is no
longer open prevents new focused claims until the selection is updated.

In **Project Settings → Milestones**, **AI Work Focus** presents the shared set of open
milestones independently of personal pins, order and the ticket-view focus strip. Changes
are staged as one set and **Apply Focus** saves the Shared setting once. Zero selected
milestones permits the ordinary queue only after applying the empty set. Unknown or closed
selected IDs stay visible. **Repair Selection** stages the remaining open selections for
review and explicit application. An unreadable setting or missing registry prevents saving.
A changed shared value while editing shows a conflict. Discard the draft and review the
current selection before applying again. The screen refreshes on the existing milestone
change stream and rereads the shared setting before writing through the existing settings
API. Like other shared settings, the final write uses the API's last-write-wins semantics.

The Workers view uses each source's authoritative worker snapshot to show the active set
and the number of Up Next tickets outside it. A clear focus removes the banner; an unavailable
source has the existing coverage/error state. An older host that omits the focus fields has
no confirmed focus status. Worker plan and orchestration refusals name unavailable work
focus and ticket or prerequisite exclusion where those reasons are returned.

The CLI `claim`, `claim-next`, and `claim-run`, and the equivalent server and MCP
claim routes use the project's focus. Assignment filters and dependencies still apply.
A store linked to projects with different focus requires a project context for new AI
work. Ticket membership is checked inside the native claim transaction. Existing
leases can be renewed and released, preparatory leases retain their status, and
human edits, milestone reassignment, and final CI verification remain available.
The dispatcher reads `focused_milestones` and `excluded_queue_count` in its coordination
snapshot. Its local queue, worker preference matches and starvation candidates honor the
shared focus. Pending CI and live claims remain visible. A planned row excluded by focus
has `outside_focused_milestones`; an open prerequisite outside focus that prevents work
has `dependency_outside_focused_milestones`. The coordinator rechecks focus and membership
at reservation and acceptance, including a focus change after a plan or offer was made.
If the offered worker already obtained a live work claim while eligible, it can acknowledge
that admitted work and finish it after focus changes. A focused queue may be empty while other Up Next work remains; the project cannot report
that its entire queue is drained in that case. Finish or stop the focused run with the
actual remaining work recorded.

Orchestration target reads and ticket-list rows report `work_focus_admitted` from the
hosting checkout. New automatic planning, replanning, readiness, direct dispatch and
hosted claims honor the result. The target checks its own setting again when starting a
claim, and the dispatcher checks admission before any assignment. A milestone setting
change wakes existing target followers through the milestone change stream. Maintainer
readiness overrides do not override focused work admission. Older hosts omit the additive
read field; upgrade participating hosts to enforce their shared focus. When the host's
shared settings file cannot be read, the detail also reports `work_focus_settings_unavailable`
(HS2-SM1DPX). The queue and new work admission fail closed. Existing provisional steps
retain their target-speculation refusal and audit rather than treating unavailable settings
as a known milestone exclusion. Human planning,
reads, existing handoffs, run replays and lease release remain available. Normal and
scheduled AI command starts require focused admission; status-preserving intake can still
classify an unassigned ticket without a work claim.

The user chooses changes to milestone focus or ticket membership as ordinary project
workflow. When a required prerequisite lies outside focus, identify the dependency for
review; do not promote its milestone or widen the setting automatically.

### Branch association (HS2-6E0H3X)

Set a milestone's optional integration branch with `milestone create|edit --integration-branch <name>`,
`hotsheet_milestones` or the checkout's create and edit requests using `integration_branch`.
Clear it with `milestone edit --clear-integration-branch` or JSON null. An omitted edit field
preserves the branch. Invalid Git branch names are refused with `invalid_milestone_branch`.
The branch is metadata for a team's existing workflow. Saving it does not create or move a Git ref.

A checkout search such as `branch:release/toolchain-2 AND milestone:"Toolchain 2.0"` finds
tickets with a linked commit reachable from that branch. Matching reads commit subjects and
explicit `Refs:` trailers under the same rules as Code Review. There is no branch value on a
ticket. Branch names are case sensitive. An unqualified name looks for a local branch first,
then a remote-tracking branch. A full `refs/heads/…` or `refs/remotes/…` name addresses that
exact ref. A missing branch matches no tickets. The checkout uses up to 2,000 commits
per branch and allows up to 16 distinct branch names per expression.

Repository Status → Commits → Milestone lists code commits associated with tickets in a
selected milestone. The checkout uses the newest 2,000 commits reachable from local branches,
remote-tracking branches and the current HEAD. Rows apply the same commit association to all
members. The local `refs/remotes/origin/HEAD` identifies the observed default branch.
**Merged** means the exact commit is reachable from its tip. **Unmerged** means Git could
prove it is unreachable with a complete commit graph. **Unknown** means the default branch
or the result is unavailable, including unreachable commits in shallow repositories. A squash
or cherry-pick with a different commit id does not count as exact reachability. The report
flags a truncated or shallow scan and unreadable ticket sources. These reads use local evidence
with no network requests.

**Index.** Two columns, `milestone_id` and the ticket's own `due_on` (schema 27); the index
rebuilds on the schema bump (docs/03 §3.2). `Index::milestone_members` feeds the roll-up. The
registry itself is read from the checkout, not indexed. Deviation (HS2-A820C1): the design
named an `effective_due_on` column, but a store can be linked by several checkouts whose
registries differ (checkout-to-store is many-to-many), so a store-level index cannot hold a
checkout-dependent value. The effective due is computed when read: `due_before` filters
match the own date or the open milestones due by then, which the caller resolves from its
registry.

**Live updates.** A member's ticket change event names its old and new milestone id
(`milestone: { from, to }`, shipped in HS2-A820C1 for server writes and for external edits
the store watcher sees). Rearm reconciliation keeps individual moves alongside the store
invalidation. The writer and watcher publish each indexed transition once (HS2-X1PCZ6). A
registry write emits one `milestones_changed` checkout event, and the checkout watcher emits
it when a pull or another process changes `.hotsheet2/milestones/`. The routes and the watcher
share one observation of the registry listing, so a server write is never announced a second
time by the watcher (HS2-D4QM8V), nor absorbed by a starting watcher's first listing
(HS2-F8SHC8). A client holding a roll-up refetches it once. HS2-FVRRQ4 follows typed local run gate changes, including direct runs, and replays
`milestone_risk_changed` for the affected local checkouts through their reviewed bindings.
The event carries only the checkout id and the change cursor. An open Milestones list or
inspector refreshes over the existing change stream without a client polling timer.

A local run becomes eligible to supersede the standing gate verdict when the target
acknowledges a direct claim or accepts dispatcher placement (HS2-TKQXYQ). A target
claim confirmed after an interrupted dispatch also qualifies. The first acknowledgement
survives bounded run history. Legacy runs with explicit gate evidence also qualify.
Only newly acknowledged placement that clears standing red risk emits an
admission-triggered checkout replay. Refusals, retries of the same operation, ordinary
lease updates and unrelated checkouts stay quiet.

## 38.7 Client

The Milestones view follows the Design v3 references attached to HS2-NSVKGE in the existing project shell.

- **Milestones view** (HS2-NSVKGE; retired from navigation by HS2-5528EM). The project sidebar no
  longer has a **Milestones** entry; **Project Settings → Milestones** is the milestone surface, and a
  saved Milestones view opens there. Its code, the `milestones` workspace view mode and its demo were
  deleted by HS2-CJF9MW; the milestone card it drew survives as `milestoneCard`. The view listed open milestones by due date, with undated
  milestones last. Each framed row shows its title, date, progress, health, and risk and clarity
  counts. Conflicted and unknown records are labeled. **Closed Milestones** expands the closed rows.
  The workspace header's **New Milestone…** action opens a dialog with Title, Due Date, Description,
  and Integration Branch. The inspector shows the branch when set (HS2-6E0H3X).
- **Milestone inspector** (HS2-NSVKGE). Selecting a milestone shows its editable due date, read-only
  status counts, and **Blocked**, **At Risk**, and **Needs Answers** sections. Each signal opens its
  ticket by click or keyboard, by its source-qualified identity, in the linked ticket reader (pushed on
  a phone), whether or not the current ticket list has loaded it; closing the reader returns to the
  inspected milestone (HS2-Q4BW16). The sections are swipeable columns, one per category with
  signals, using the grid ticket sidebar's column board: one near-full-width column with the next
  peeking, snapping to a column when a swipe is released; a lone category fills the width. Each
  column is headed by its title and count only (no Select all), sits on the inspector's own surface
  without a lowered panel, and is as tall as its cards; the whole inspector scrolls vertically, so the
  milestone header scrolls away with the columns (HS2-MSQQVP). Each column shows its tickets as the
  shared ticket cards the list and Columns use, one card per ticket with its reasons
  on the card's context line (warning, or danger for a red gate or overdue); the cards come from the
  milestone's member rows, reloaded with each roll-up refresh and after any ticket change, including this client's own edits (HS2-9WXBGF). While a milestone's rows are loading, a
  ticket without a row paints nothing in place of its card: the column keeps its title and count
  and shows its loading status (`0 of 2 loaded`) until the cards arrive. The rows of the last eight
  inspected milestones stay cached, so switching back shows their cards at once and the fresh read
  reconciles them (HS2-F4GWJY). A ticket that its source cannot read, after the read settles, is
  a plain item with its title and reason at the end of its column, counted in the column's header
  (HS2-MSQQVP). Inspector cards open the
  reader and never select workspace tickets, offer Up Next or drag (HS2-TB9YAR). Right-clicking a
  card, or its keyboard context-menu key, opens the ticket context menu for that ticket alone, even
  when the ticket list has not loaded it. The workspace selection is unchanged. Up Next is absent,
  Duplicate is disabled because it copies the list's selection, and group choices are not offered
  (HS2-9WXBGF). The footer shows health and progress. **Show Tickets** and double-clicking the milestone
  both open the ticket list with a `milestone:` filter. **Edit Milestone…** opens the editor with
  **Close Milestone…** at the start of its footer. Edit and close or reopen also appear in the row's
  context menu. The inspector's menu offers Delete, and a close with open members offers Move Open
  Tickets to another milestone. The view and inspector follow replayable registry and member
  changes through the checkout's existing event stream.
- **Ticket Timeline tab** (HS2-Y9V4NB). Before the activity list, the **Milestone** section
  shows the selected milestone's name, date, and progress. Change or clear the link from the
  row. The **Due** row identifies an inherited deadline with “From the milestone”; edit or
  clear the ticket's own date in the date editor. Each control explains a missing source
  capability.
- **Composer and bulk** (HS2-Y9V4NB). The new-ticket composer accepts an open milestone and
  keeps the choice with the draft. It fits beside Priority or uses the full width when
  stacked. A list or column selection gets **Set Milestone…** in its context menu. The bulk
  picker can assign or clear the selected tickets' milestone and supports undo.
- **Project Settings → Milestones** (HS2-VNQ4AS, HS2-0QGM8S). The page shows the Milestones view's
  cards (flag, title, health, due date, progress, blocked / at-risk / question chips) in the project's
  shared order: open milestones first, then a collapsible **Closed Milestones** section. Selecting a
  card (click, Enter or Space) shows it in the right sidebar's milestone inspector, whose empty state is
  "Select a Milestone to See Its Details". Each viewer's pins are private to the checkout and never
  change that order. A pin toggle sits in each card's top-right corner (HS2-YJSB09). The card's title
  row and due line take Kerf's 8px left control inset, so they start on the progress bar's left edge
  (HS2-C3F826; Kerf's bar sits 1px further in until KF-SKK87D offers its exact column). Double-clicking a
  card opens the Edit Milestone dialog (HS2-FVA59D). A secondary click, Shift+F10 or the context-menu
  key opens the card's menu: **Pin**/**Unpin**, **Edit…**, **Move Up**, **Move Down**, **Delete…**
  (the shipped delete confirmation; HS2-G39B4Y). The workspace toolbar's "…" (**More Actions for
  Selected Milestone**; **Show Selected Milestone Actions…** in its narrow overflow menu) opens the
  selected card's same menu below itself, and is disabled while no card is selected. A selected closed
  milestone keeps that route while the Closed section is collapsed (HS2-S0AC2V, HS2-JK2XD0). A move applies relative to the neighboring card in the
  latest saved order. Cards also reorder by drag, or by Alt+Shift+ArrowUp/ArrowDown on the focused
  card, within their Open or Closed list (Kerf `wireListReorder`, HS2-V89JFR). Dragging selected cards
  moves them together in their current order. Each drop becomes relative moves in the shared order. The Settings page restores its values after reload, keeps projects separate, follows shared
  registry changes through the checkout event stream, and offers Retry when an operation fails.
  Its page toolbar carries the Milestones view's primary **New Milestone…** action (compact
  **Milestone…** on narrow layouts), which opens the same New Milestone dialog. The new milestone
  joins the shared order at once (HS2-81Z203). **Edit…** opens the same Edit Milestone dialog as the
  Milestones view (title, due date, description, integration branch, Close Milestone…). Pins and order
  are kept, and the saved title shows at once (HS2-ZVFBV6).
- **Milestone focus in ticket views** (HS2-HC6CVE, HS2-FTX6RC). Every ticket view (Queue, Backlog,
  Archive, Trash and custom views) focuses on the **shown milestones**: a default set plus the
  viewer's eligible pins. The parsing-errors list and the All Tickets search scope are unchanged.
  - **Default set** (HS2-P7VXRC). Without any pin, a view still shows up to three open milestones:
    the open milestones with the earliest due dates, all of them when fewer than three are open.
    Dated milestones fill the set first. Undated milestones fill only the slots left when fewer than
    three dated milestones are open, in name order, so an undated catch-all such as Future Work
    never crowds out a dated milestone; pin it to show it. Equal due dates order by name
    (case-insensitive). Only `open` milestones qualify, so closed milestones and unnamed placeholders
    for unknown ids never do. Pins are private to each viewer, and a remote tab is a different viewer,
    so this set is what a fresh or remote viewer sees. Pinned milestones show in addition.
  - **Order.** Lanes and focus choices run latest due date first. Undated milestones come last,
    then by title (case-insensitive). The shared Settings order does not apply here: milestones have
    no creation time, so "newest first" means the latest due date (maintainer answer, 2026-12-07).
  - **Closed pins.** Closing a milestone keeps its pin. Archive, Trash and custom views, which can
    hold finished tickets, show its lane and choice; Queue and Backlog hide it, and its tickets fall
    into Other Milestones there (HS2-FTX6RC). A pin whose milestone was deleted is ignored.
  - **List View lanes.** With at least one shown milestone, every ticket view in List View lays its
    tickets out as board lanes under the focus strip (HS2-FTX6RC): one per shown milestone, then **Other Milestones** with
    tickets in every other milestone and tickets with no milestone. Each lane keeps the view's
    sort, ticket groups, selection and context menu. Lanes are not statuses, so a ticket dropped on
    a lane is not moved. The view's one Load More continues in the lane of the last loaded ticket,
    and lane counts read "at least" while more remain. Running jobs show in Other Milestones.
    With no milestone shown the view stays a list. Phones page through the lanes one at a time.
    The strip's choice narrows the lanes: **All** keeps every lane, **Pinned** keeps the pinned
    milestones' lanes, and a milestone choice keeps that milestone's lane alone. **Other
    Milestones** shows only under All (maintainer answer, 2026-12-16).
  - **Focus follows a moved ticket (HS2-Z974RD).** A ticket whose milestone changes moves to its
    new lane as a newly drawn row. When it had keyboard focus, focus and selection follow it there,
    whether the change came from its menu (pointer or keyboard) or from elsewhere, so Cmd/Ctrl+Z
    and arrow keys keep working on it; its lane scrolls it into view. A dialog opened from the row
    returns focus to the row when it closes. Focus stays wherever the person put it after leaving
    the row; focus that other code moves while the row is still settling into its lane, such as a
    reopened sidebar handing focus to its own control, does not count as leaving it.
    On a phone's paged lanes (HS2-ZRP82Y), the person's own move (from the row's menu, a dialog,
    or a key such as Cmd/Ctrl+Z) turns the pager to the row's new lane. A move made elsewhere keeps
    focus on the row but leaves the pager on the lane the person is reading.
  - **Focus strip.** Every ticket view shows a one-row strip above its Columns View board and its
    List View lanes (HS2-FTX6RC): **All**, **Pinned**, and one choice per shown milestone. **Pinned** appears only while
    the viewer has an eligible pin, and shows tickets in the pinned milestones only, not the default
    set (HS2-P7VXRC). A milestone choice shows that milestone alone. The status
    columns keep their pagination, and a focused column counts its loaded matches ("at least" while
    the status has more). The strip is centered while it fits and starts at its leading edge,
    scrolling sideways, when it does not. It sits at the board's top edge with an 8px space
    below it, so it reads apart from the column headers (HS2-PNQX7K). Backlog, Archive and Trash
    keep their single column, narrowed by the strip like Queue's status columns. The browser
    remembers each project's choice per view across reloads, so focusing a milestone in Backlog
    does not narrow Queue (HS2-FTX6RC); a choice saved before per-view memory applies to Queue. A choice whose milestone is no
    longer shown falls back to All, and returns once it is shown again; a remembered **Pinned** falls
    back to All while nothing eligible is pinned, and returns with the next pin.
  - **Freshness.** Opening one of these views reads the viewer's pins and the registry once per
    project; the default set needs the registry even with nothing pinned (HS2-P7VXRC). A pin changed in Settings applies at once, and
    milestone change events refresh both. No view polls.
- **Project Settings → General** gains the **Time Zone** select (§38.3, HS2-SZF152).
- **Rows.** No new row element in v1: the shared summary-row contract stays as it is;
  `milestone:` search and the filtered list cover finding members.
- **Phone.** Settings → Milestones is a list; the inspector opens as the overlay rail (HS2-5528EM).

## 38.8 Orchestration

### Milestone prerequisite (HS2-2CR7H3)

`milestone` is a prerequisite kind beside `ticket` and `validation` ([§26.15](26-orchestration-projects.md#2615-prerequisites-and-readiness-hs2-42tara)). The rule is
**chosen per step** (maintainer answer):

| Kind        | Fields                                       | Rule               | Holds when                                                                                       |
| ----------- | -------------------------------------------- | ------------------ | ------------------------------------------------------------------------------------------------ |
| `milestone` | `target_id`, `milestone_id`, `rule`, `gates` | `members_finished` | The milestone has at least one member, and every member is confirmed finished with `gates` green |
| `milestone` | `target_id`, `milestone_id`, `rule`          | `closed`           | The milestone's registry state is `closed` with `closed_reason: completed`                       |

- A define request accepts the registry id or title in the target project's checkout
  and stores the canonical id. The read uses the target's `tickets_read` authorization.
  The hosted read returns registry state and members across the checkout's Git
  ticket sources. Each orchestrating machine keeps its own observation. A target
  registry or ticket change wakes the follower to refresh membership and readiness.
  The read lists one row per counted member up to the cap, uniquely identified by
  source and native ticket id. An incomplete list or duplicate row cannot confirm
  readiness. A malformed refresh leaves the prerequisite stale until a valid read.
- **`members_finished`** (the default). Defining the step reads the milestone's members
  through the gate as `tickets_read` and stores each as an observation; readiness refresh
  re-reads membership. A member confirmed not finished, or with a red gate, is `blocked`
  (`milestone_member_open`, `milestone_member_red_gate`, each naming the member); an
  unreadable member is `stale`; a member resting on an unconfirmed integrated commit is
  `provisional`; an empty milestone is `blocked` (`milestone_empty`). The milestone's own
  open or closed state does not matter under this rule, so closing a milestone may itself be
  the step the prerequisite gates. A member that another step works is an edge of the plan
  graph, so a cycle through a milestone is found. At most 256 members
  (`milestone_too_large`), keeping reads bounded. A member added after confirmation makes
  the prerequisite not hold again at the next refresh. An ordinary confirmed start
  keeps running. Speculative work retains a separate membership hold.
- **`closed`.** Holds as soon as the registry says closed as completed, whatever its members
  are. Open is `blocked` (`milestone_open`); closed as not planned is `blocked`
  (`milestone_not_planned`); a reopen after confirmation makes it not hold again at the next
  refresh.
- **Both rules.** A milestone the target's registry does not name, or a conflicted registry
  file, is `stale` (`milestone_unavailable`, `milestone_registry_conflict`), never satisfied.
- Set the rule on `orchestration readiness define` with
  `--requires-milestone <target>:<id or title>` and
  `--milestone-rule members-finished|closed`. MCP `hotsheet_targets`
  `readiness_define` and HTTP `POST /checkouts/{owner}/orchestration/readiness/define`
  accept `prerequisites[].kind: milestone` with `rule`. The inspector's Plan and
  Prerequisites sections word each rule: "Milestone Toolchain 2.0: 6 of 20 tickets not
  finished: API-15, WEB-35, DOC-9 and 3 more. Due Fri, Dec 4", or "Waits for Milestone
  Toolchain 2.0 to close".
- **Speculative start (HS2-VPD0ZV).** An opted-in step may start ahead of a
  pending member gate after both policies and the exact, current member tickets
  authorize it. The orchestrator records the membership and the gates it relied
  on. It confirms the work only after the same membership satisfies its rule.
  A temporary read failure holds the assignment. A changed membership or plan
  requires explicit recovery, including when a member is replaced at the same
  count. See [§26.22](26-orchestration-projects.md#2622-provisional-work-across-targets-hs2-jsf985).

### Due dates in scheduling (HS2-QY5YRN)

The scheduler already scores `WorkItem.due_at_ms` (`due`: overdue 2000, within a day 1000,
within a week 300; docs/26 §26.17). The target ticket read (`TicketSeen`, `ReadyItem`) gains
`due_on` and `milestone`; readiness reads the milestone's registry `due_on` and the target
project's `time_zone` with it, and `due_at_ms` is the deadline instant (§38.3) of the
effective due. No new score term. Because the zone is a shared project setting, every
machine scoring the same target computes the same instant.

**Shipped (HS2-QY5YRN).** The target's server answers the ticket read with a `due`
object: the ticket's own `due_on` and `milestone` (only with the provider's `due_dates`
and `milestones` capabilities, so GitHub and other providers without them yield none),
the milestone's registry `due_on` while it is open, and the project's `time_zone`. The
orchestrator keeps it as `TicketSeen.due` and derives the effective due and its instant
(`hotsheet_ticketing::orchestration::TicketDue::effective`). `scheduler plan`, `tick`
and the decision log report the instant behind each `due` term as `score.due_at_ms`;
`scheduler explain` adds `due` (`due_on`, `source` `ticket`/`milestone`, `milestone`,
`time_zone`, `at_ms`), shown as the Due row of the Orchestration view's Why It Is Not
Running section. A ticket edit, a milestone write and a time-zone change refresh planned
tickets through the target feed and wake the scheduler when a date moved. Registry and
time-zone edits share the replayable `milestones_changed` event. For Git checkouts,
the hosting server also detects an effective zone change from a standalone
`hotsheet-cli settings set time_zone …` or from Git updating the shared settings file
(HS2-WSZ6HY). The hosted settings route and its watcher report the same change once.
Saving the same effective zone or changing an unrelated setting leaves deadlines alone.

## 38.9 Format and compatibility

- `milestone` and `due_on` are optional ticket frontmatter keys, omitted when unset. Older
  readers keep unknown keys verbatim (docs/19 §19.2, as `orchestration_links`), so no version
  marker is needed and files written before this read with neither.
- The registry is a new directory; an older build ignores it. Its managed `.gitignore` line
  is added by the next `link`, `init` or local settings write, as for `groups/`.
- `time_zone` is a new shared settings key; an older build ignores it.
- The `hs-milestone:` label is new; an adapter older than the mapping shows it as an ordinary
  tag. Acceptable before the first public release (docs/19 §19.1).
- The index schema bump rebuilds the derived index; no ticket file is rewritten.
- No migration: there is no earlier milestone data. A project that used a `milestone` tag or
  group keeps it; converting is a person's act (relink with `edit --milestone` or bulk edit).

## 38.10 Test plan (implementation is T2)

| Layer                | Covers                                                                                                                                                                                                                                                                                                                           |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Registry unit        | Round trip and stable key order; unknown keys kept; title rules and duplicate titles; close and reopen add and remove `closed_reason` and `closed_at`; conflict markers and unparseable JSON read as `conflicted` and refuse writes; the lock serializes concurrent creates; idempotent repeats commit nothing                   |
| Registry Git         | A commit holds only registry files; coalesced server commits; push and every waiting state of docs/35 §35.7; two clones creating different milestones merge clean; two clones editing one file conflict and read as conflicted until resolved                                                                                    |
| Model unit           | Ticket `milestone` and `due_on` parse and serialize; omitted when unset; last-writer-wins merge; copy and move carry or drop the id by capability                                                                                                                                                                                |
| Time zone unit       | Default UTC; shared-only scope; invalid names refused on write and read as UTC; deadline instant on ordinary days and both daylight-saving transitions; overdue exactly at, before and after the instant; relative words across a zone change                                                                                    |
| Roll-up unit         | State matrix: each member status and close reason in and out; reopen; move (tombstone excluded, destination counted); trash and restore; empty then refill; cross-source member; unknown id; unreadable source; each signal at, below and above its threshold; health precedence including `dropped`                             |
| Index                | Members by id across stores; rebuild after the schema bump; effective due with and without a milestone date, and with a closed milestone                                                                                                                                                                                         |
| CLI / MCP / HTTP     | Parity per §38.6 on a real server with isolated homes; title and id resolution; unknown title refused; no-registry refusals; capability refusal before any request; delete clears members first                                                                                                                                  |
| Providers            | Fakes matching real GitHub, GitLab and Jira label shapes: one label written, a second label replaced, several labels read as the lowest with `multiple_milestones`; live tests in HS2-6BKPP6 against the safe test repositories                                                                                                  |
| Readiness            | Both rules: member added after confirm, member reopened, red gate, unreadable member, empty, closed, closed as not planned, reopened, unknown id, conflicted file, cycle through a member, provisional member, more than 256 members; order-independence                                                                         |
| Scheduler            | Effective due from ticket only, milestone only, both (earlier wins), closed milestone ignored; the same instant from two machines with different device zones                                                                                                                                                                    |
| Browser (Playwright) | Milestones view and inspector; New Milestone…, Edit…, Close and Reopen; Set Milestone… and clear, both ways (control to state, state to control); Time Zone select; roll-up updates on a change event without polling; disabled controls on a source without the capability; 1440, 1100 and 390 px in both color schemes; WebKit |
| Visual QA            | docs/manual-test-plan.md rows for the view, inspector, Timeline milestone section and Time Zone setting                                                                                                                                                                                                                          |

## 38.11 Implementation split

Filed after sign-off; each ticket is a follow-up of HS2-8T71YW and names the approved
`Design v1` captures it builds.

| #   | Ticket     | Scope                                                                                                                                                                                                                                                           | Blocked by             |
| --- | ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------- |
| 1   | HS2-9PYNCN | Registry storage and sync: `.hotsheet2/milestones/` format, lock, conflicted state, `.gitignore` line, commit and publish through the group registry machinery, `milestones_changed` (shipped, with the registry's create/list/show/edit/close/reopen surfaces) | —                      |
| 2   | HS2-SZF152 | Project time zone: shared `time_zone` key, validation, deadline-instant helper, Project Settings → General select                                                                                                                                               | —                      |
| 3   | HS2-A820C1 | Git model, index, roll-up and surfaces: ticket `milestone` and `due_on`, capabilities, index columns, `milestone_rollup`, CLI, MCP and HTTP per §38.6 (shipped)                                                                                                 | HS2-9PYNCN, HS2-SZF152 |
| 4   | HS2-NSVKGE | Milestones view and inspector, New/Edit/Close/Reopen/Delete dialogs, Move Open Tickets to…, /ux-demo states (shipped)                                                                                                                                           | HS2-A820C1             |
| 5   | HS2-Y9V4NB | Ticket Timeline Milestone section and Due row, composer, bulk edit, context-menu Set Milestone… (shipped)                                                                                                                                                       | HS2-A820C1             |
| 6   | HS2-2CR7H3 | Milestone prerequisite with both rules                                                                                                                                                                                                                          | HS2-A820C1, HS2-9PYNCN |
| 7   | HS2-QY5YRN | Due dates into scheduler work                                                                                                                                                                                                                                   | HS2-A820C1, HS2-SZF152 |
| 8   | HS2-6BKPP6 | `hs-milestone:<id>` labels and ticket due dates on GitHub, GitLab and Jira, with live tests; shares label plumbing with HS2-PQ4A2C                                                                                                                              | HS2-A820C1             |

HS2-PX50E8, the earlier single client ticket, is superseded by HS2-NSVKGE and HS2-Y9V4NB.
HS2-VNQ4AS adds personal milestone pins and shared ordering in Settings (§38.7). HS2-HC6CVE applies those pins to ticket views (§38.7, shipped).
HS2-6E0H3X adds integration branch metadata, checkout branch search, and milestone commit reachability (§38.6).
