# 02. Default Git Ticket Provider

> **Status: Confirmed default provider; no longer universal** (revised by
> HS2-QJ5TCT, 2026-08-26). Git-repo file-per-ticket storage,
> ULID IDs with an **all-caps** slug, **inline notes with timestamp-ordered UUID
> ids**, and **attachments support** are approved. The load-bearing addition from
> that review: conflict resolution must be **almost entirely automatic** — see the
> semantic merge driver in §2.7.

## 2.1 The default-provider bet

For the built-in **`git` ticket provider**, tickets are plain files in git
repositories. Git is that provider's single source of truth. Everything else—the
SQLite index, checkout-local worklist Markdown, and UI—is derived and rebuildable.
`<checkout>/.hotsheet2/worklist.md` belongs to the code checkout, not a ticket store:
it aggregates the checkout's configured sources and stays machine-local while those
authoritative sources synchronize through their normal providers.

The `.hotsheet2` checkout directory is HS2-owned. HS1 continues to own `.hotsheet`, so
running both generations in one code checkout cannot overwrite either product's settings,
store pointer, or generated worklist.

Git storage is not required for every project. The provider-neutral architecture in
[16](16-external-sync-interface.md) lets GitHub Issues, Jira, and other trackers be
authoritative directly, and one code project can connect multiple ticket providers.
There is no automatic cross-provider mirroring; explicit idempotent copy/move handles
intentional transfer.

**Every store is a git repo — always, even local-only ones** (maintainer,
2026-08-19). There is no "plain files, not a repo" mode. A store that isn't shared
is just a git repo with **no remote**: it still has commits, history, branches, and
automatic conflict resolution locally. This keeps one uniform storage model (and
one backup story — git history) across shared and private tickets alike.

Why this beats the HS1 PGLite approach:

- **Inspectable & diffable.** `git log`/`git diff` show ticket history for free.
  A user with a text editor can read and repair anything.
- **Selective sharing with real ACLs.** A store can be a GitHub repo with
  GitHub's own permissions; another store stays local-only. The app doesn't
  reimplement access control.
- **Versioned with the project.** Tickets can live beside the code they describe,
  under the same git the team already trusts.
- **No opaque-blob fragility.** HS1 needed tiered snapshots, backups, a repair
  subsystem, cluster eviction, and a `template1` pin to keep an embedded Postgres
  cluster alive across upgrades. Files + git eliminate that entire class of work —
  git _is_ the backup and history.
- **Distribution-native.** Offline edits, clones, and merges are git's core
  competency. No central DB writer.

## 2.2 A "store" and a "project"

- A **store** is a git repository (or a designated root within one) that holds
  tickets. It has a small metadata file and its own visibility/sync policy.
- A **project** references **one or more stores**. A project is the unit the UI
  shows as a tab; a store is where a given ticket physically lives.

A project references multiple stores because (per the ticket):

- some tickets need **different access permissions**, enforced externally (e.g. a
  private GitHub repo vs. a public one);
- some tickets are **single-user and/or local-only** (never pushed anywhere).

**Project config** (`~/.hotsheet2/projects/<project-id>.json`, or a
`.hotsheet2/project.json` in the project root — see §2.8):

```jsonc
{
  "id": "01J9Z…", // ULID
  "name": "Hot Sheet 2",
  "stores": [
    {
      "id": "main", // stable machine key (referenced by config + index)
      "name": "Team backlog", // human label for the UI (optional)
      "path": ".hotsheet2/tickets", // relative to project root, or absolute
      "visibility": "shared", // "shared" | "local"
      "sync": { "mode": "git-remote", "remote": "origin", "branch": "main" },
      "default": true, // new tickets land here unless directed
    },
    {
      "id": "security",
      "name": "Security (private)",
      "path": "~/hotsheet-private/acme",
      "visibility": "shared",
      "sync": { "mode": "git-remote", "remote": "origin", "branch": "main" },
    },
    {
      "id": "scratch",
      "name": "My scratch",
      "path": ".hotsheet2/local-tickets",
      "visibility": "local",
      "sync": { "mode": "local-only" }, // still a git repo — just no remote configured
    },
  ],
}
```

- **Every store is a git repo — no exceptions** (maintainer, 2026-08-19). A
  `local-only` store is simply a git repo with **no remote configured**: it still
  gets commits, history, branches, and the semantic merge driver locally — there is
  just nothing to fetch or push. So even purely local tickets keep full git history,
  and git is their backup too.
- A designated root counts only when its enclosing repository tracks the store's
  `hotsheet-store.json`. A store that merely sits inside an unrelated checkout (for
  example under its ignored `target/`) is not owned by it: Hot Sheet never borrows that
  checkout's history for the store, and `hotsheet-cli doctor` names the recovery
  (make the store its own repository, or track it as a designated root) (HS2-ABV2J3).
  `init`, `bootstrap`, import, and autocommit act on that owner, never on the presence
  of `<store>/.git`: re-running `init` on a designated root never nests a repository, and
  every commit Hot Sheet makes there stages and records only the store's own paths,
  leaving the user's other staged changes, branch, and remotes alone (HS2-V6JEBR,
  docs/04 "Git ownership on init and recovery"). A designated root is published through
  its enclosing repository’s normal branch workflow after reviewing the entire outgoing
  history. A standalone ticket repository is the option for independent publication
  (HS2-X76TFB).
- Only an owned or designated store is admitted as a ticket source: linking, checkout
  sources, server hosting, the MCP backend, and Git providers all refuse any other layout
  with the same recovery step. The machine bootstrap anchor
  (`${HOTSHEET_HOME}/server-bootstrap.hs2`) is metadata-only and never a ticket source
  (HS2-726EXJ, docs/04 "Ticket-store admission").
- `sync.mode: git-remote` stores have a remote and participate in push/pull;
  `local-only` stores have none. `visibility: local` additionally marks a store as
  private to this machine/user — gitignored from the _project_ repo (or kept as its
  own separate repo) so it isn't shared even incidentally.
- A ticket's **store is part of its identity for routing** (which remote, which
  permissions) but not its global ID — IDs are globally unique across stores
  (§2.4), so a ticket can be referenced (e.g. `blocked_by`) across stores.

### 2.2.1 Store identity & membership — how you know which store a ticket is in

Three layers of "which store," from machine to human:

- **`id`** — a stable, project-unique machine key (`main`, `security`, `scratch`).
  The project config and the index reference stores by `id`; it never changes.
- **`name`** — an optional human label for the UI ("Security (private)").
- **`ticketPrefix`** (per store, in `hotsheet-store.json` — §2.3) — the **at-a-glance
  human signal.** Give each store its own prefix and a slug _shows_ its store:
  `HS-7F3K9Q` lives in the team backlog, `SEC-2M8XQ1` in the security store. This is
  the cheapest "which repo is this?" cue there is. The prefix can be changed later
  (Settings → Ticket sources → the Git source, or `hotsheet-cli prefix <PREFIX>`); only
  tickets created afterwards use it, because each ticket records its slug at creation, so
  existing references stay valid (HS2-8QJ6W3). A prefix is 2 to 16 letters or digits
  starting with a letter.

**Store membership is _positional_, not a frontmatter field.** The store a ticket
belongs to is simply _the store whose `tickets/` directory physically contains its
file_ — nothing in the ticket file records its store. This is deliberate: a copy or
move is then just a file in a different store root, with **no stale `store:` field
to reconcile** and no way for the file to disagree with its location. The **index**
records the derived `store_id` (recomputed from location on every reindex) so the UI
can filter/group by store fast, and it keys a ticket by **`(store_id, id)`** — a
ticket's full identity is _store + ULID_. A global ULID still resolves to exactly
one **live** ticket (see the move tombstones in §2.13).

## 2.3 On-disk layout of a store

```
<store-root>/
  hotsheet-store.json         # store metadata (schema version, prefix, id strategy, instance id)
  tickets/
    6X/                       # final 2 random ULID characters (see §2.5)
      01J9ZK3M7Q8F2N4V6Y3B5D7H6X.md
    AV/
      01ARZ3NDEKTSV4RRFFQ69G5FAV.md
  attachments/
    01J9ZK3M7Q8F2N4V6Y3B5D7H6X/
      01J9ZK3M7Q8F2N4V6Y3B5D7H7Y/
        screenshot.png
```

`hotsheet-store.json`:

```jsonc
{
  "schemaVersion": "hotsheet/v3-random-suffix-shards",
  "ticketPrefix": "HS", // display prefix; the dash is added automatically
  "idStrategy": "ulid",
  "shard": "id-suffix-2", // final 2 random ULID characters
  "instanceId": "01ARZ3NDEKTSV4RRFFQ69G5FAV", // stable across directory moves
}
```

New stores receive an `instanceId` at initialization. Reinitialization preserves
the existing value. A legacy linked store without a recorded identity remains
listed, but checkout reads cannot adopt it solely because its old path still
contains a valid store. A reviewed recovery assigns an identity when necessary;
the metadata change uses the store's normal automatic Git commit path when
automatic commits are enabled (HS2-RQXJQV).
The primary store also receives a legacy identity when its server starts, so
unscoped routes can pin it for that process lifetime (HS2-34XE8B).
Checkout links record that identity in their machine-local registry and use
it to verify a later relink. The instance id identifies the store lineage:
a copy of the repository and metadata intentionally carries the same id.
Ordinary checkout ticket and data reads recheck a recorded identity against the store
currently at the linked path. If another valid store replaces it in place, the
server refuses that checkout's route until the original is restored or the source
is removed and the replacement added explicitly; unrelated checkouts remain
usable. These reads do not assign an identity to a legacy store.
Checkout metadata and Ticket sources settings remain accessible for a mismatched
link. The provider list reads only identity metadata, labels the mismatch, and
keeps remove/add controls available without hosting or reading replacement tickets
(HS2-AGC4ZT).
If the recorded source path is missing or its store metadata cannot be read, the
settings route likewise reports **Store unavailable** and keeps repair controls
available. Restoring the original path clears that state without a relink;
ordinary checkout ticket reads remain blocked until then (HS2-N4X1WG).
The server checks its pinned primary identity before unscoped primary-store
reads and writes. Replacing that path yields a conflict until the original
store is restored or the server restarts to select the replacement; other
hosted stores remain accessible.
The shared server health probe remains live and reports the primary conflict
without reading replacement tickets.
If a pre-identity link has no recorded id, a reviewed recovery may keep its
current path or point it at a moved store without claiming proof of continuity.
The checkout registry stores its former locator in
`unverified_store_sources`, keyed by the current connection id. Shared links and
later verified moves retain that warning; removing the source removes it.

**Sharding uses the final two ULID characters.** ULID prefixes encode time, so active
stores otherwise concentrate nearly every ticket in the same `01/` directory. The
final characters come from the random component and distribute tickets across the
1024 Crockford-base32 buckets without coordination.

### 2.3.1 Corruption resilience — one bad file never hides the store

Writers never create a transiently corrupt file in the first place: a ticket rewrite is
staged as a hidden non-`.md` sibling and renamed over the ticket, so a concurrent reader
(another CLI process, the server's watcher or reconcile) sees the old or the new
complete file, never an empty or partial one (HS2-P2178F).
Ticket read–revise–write operations hold a store-root advisory lock across read,
revision, and file replacement (HS2-SVKB1V, HS2-RN7WS6). The path-scoped autocommit of
those files runs immediately _after_ the lock is released (nested store-pair
transactions defer to the outermost one), so one writer's git commit — hundreds of
milliseconds on a large store, seconds under index contention — never convoys other
writer processes (HS2-0DH8ZS). A no-op update patch writes and commits nothing. This includes
notes and AI ratings, general edits, claims, close actions, assignments, and
attachment metadata and activity. Cross-store copy and move lock both stores in
path order. The lock is re-entrant on the thread that holds it, so a multi-ticket
operation can hold every involved store (taken in the same canonical path order) while
single-ticket operations run inside it; the checkout batch uses this to land all of its
tickets or none (HS2-A8TTD7). The persistent `.hotsheet-note-mutation.lock` file retains its original
name for compatibility and is Git-ignored; a crashed writer releases the OS lock,
and the next writer reads the current ticket after acquiring it.

The store's managed `.gitignore` keeps machine-local files out of its history
(HS2-457FGS). Every opened store, and every sync pass before it stages anything, makes
sure it lists Finder's `.DS_Store`, the two lasting store-root locks
(`.hotsheet-note-mutation.lock` and `providers.json.lock`, the sibling lock every
provider-configuration writer takes), and `.*.tmp`, the staged sibling of an atomic
replace that exists only between its write and rename. A lasting lock an older client
committed is removed from the index (never from disk) by the next sync pass or
repository-wide commit, so a process that holds it keeps its inode on every clone that
runs this version. The list also names the legacy store-root `providers.json`, which is
per machine now (§2.11.1, HS2-1M8E9D, HS2-7QPJ05) and leaves the index the same way.
It also names `.hotsheet2/.resource-claims-config.lock`, the lasting lock every writer
of the store's shared resource-claims registry (`.hotsheet2/resource-claims.json`) takes
beside it (HS2-JBF90Q): a sync once committed it into the shared history, and a copy
already committed leaves the index the same way.

The list also names the machine-local runtime directories a server or CLI fills after
the store exists: `metrics/local/` (live-state record, peaks and history),
`metrics/raw/` (raw usage events), `activity/recent/`, and `local/` (the per-user read
overlay). Their writers still check for their own line, but a new or imported store
already commits all of them with its first commit, so hosting it leaves `git status`
empty (HS2-HSHT2G). An older store gains the lines when it is next opened, and the next
ticket commit, or the HS1 backup step's own `.gitignore` commit (§7.3), records them.

A single unparseable ticket file must never make a whole project un-openable. Store
enumeration is therefore resilient: `FsStore::list_tickets_resilient` returns every
healthy ticket **plus** a separate report of the files that failed to parse
(`CorruptTicket { path, id, slug, error }`), and the index reconcile/rebuild that runs on
project open skips an unparseable file (with a warning) instead of aborting. The server
counts the healthy tickets and surfaces primary-store corrupt files on `/health`
(`corrupt[]`). For a checkout linked to one or more stores,
`GET /checkouts/{reference}/corrupt-tickets` aggregates the same diagnostics with store
attribution (`store`, `store_path`, `path`, optional `id`/`slug`, `error`, and `error_code`:
`invalid_ticket`, `upgrade_required`, or the in-place repairable `unsafe_attachment_filename`,
17-ticket-file-format.md, HS2-39CT3J) so clients
can show them for recovery rather than letting them silently vanish. When a previously
healthy indexed ticket becomes unparseable, the watcher retains its last healthy cache
row but still emits a replayable `changed` invalidation; the client's resilient refresh
then lets the diagnostic supersede that stale row immediately. An authenticated
`POST /checkouts/{reference}/corrupt-tickets/repair` validates that the exact path is
still corrupt and creates one idempotent, high-priority Up Next repair ticket in that
same store. The repair request leaves the unreadable file intact. The equivalent
headless command is `hotsheet-cli -C <store> doctor --create-repair-ticket <reported-path>`
(HS2-K4HPAN). Both entry points revalidate the path in the selected store and find or
create the repair ticket under the same store lock. Overlapping requests return the
same open ticket (HS2-CTX7A5). The HTTP call does this on the blocking pool.
Newer-format diagnostics require a newer release to preserve unknown fields. The strict
`list_tickets` (fail on first bad file) remains for callers that want it. Prevention: the
serializer never emits output the parser rejects — in particular a ticket with no notes
emits **no** notes block at all, so it can never leave a dangling
`<!-- hotsheet:notes:begin -->` without its `…:end` marker (the exact shape that first
triggered this).

A Git checkout or rebase can remove a ticket after the index enumerates its path but
before it reads the bytes (HS2-PT0Y8A). The index treats only `NotFound` as an absent
file: it skips that path during rebuild or removes its cached row during reconcile,
then keeps the project and healthy tickets available. It logs the ticket ULID and
index operation without logging ticket content or a machine-local path. Other read
errors still fail the operation. A later checkout that restores the file reindexes
its actual bytes; the index never recreates ticket content.

Store schema 3 retains the bounded-notes guard and changes ticket placement from the
first two ULID characters to the final two. Schema-2 stores remain fully readable and
writable at legacy prefix paths until explicit activation, so installing or rebuilding
a client does not alter a live store underneath older processes. Schema-1 writes still
require activation. `hotsheet-cli activate-format
--acknowledge-pre-release-breakage` writes every healthy ticket to its suffix shard,
removes the corresponding legacy path, and advances metadata to
`hotsheet/v3-random-suffix-shards` only after all moves succeed. Corrupt ticket bytes
stay in place for recovery. The migration holds the store's ticket lock throughout, so a
current writer waits and then edits the migrated copy. It is safely repeatable after
interruption: when both copies of a ticket exist, the suffix copy (where every later edit
landed) is kept and only the legacy copy is removed, and an unreadable suffix copy leaves
both files for recovery. The metadata is replaced atomically, so a crash leaves the old or
the new file, never a truncated one (HS2-F8WJG2). The command
announces that older processes must be stopped. An older HS2 binary rejects the schema-3
guard with upgrade guidance instead of writing a duplicate prefix-path ticket. See
`docs/TEST-COVERAGE.md` → `corruption-resilience`.

The complete lifecycle contract is in [19](19-format-compatibility.md).

## 2.4 Ticket IDs — ULID, no central sequence

The ticket requires IDs that are **UUID/random-based instead of linearly
increasing**. We use **ULIDs** (128-bit, Crockford base32, 26 chars):

- **No central writer.** Any client, CLI, or offline device mints an ID with no
  coordination. This is the whole point — a linear Postgres sequence can't exist
  in a distributed, git-merged world.
- **Collision-free** in practice (80 bits of randomness per millisecond).
- **k-sortable.** A ULID's leading 48 bits are a timestamp, so lexicographic sort
  ≈ creation order — we get a sensible default ordering _for free_, without a
  counter, and IDs shard evenly by their trailing random bits.

**Human-facing form.** Users don't want to read a 26-char ULID. Each ticket also
carries a **short display slug**, rendered in **ALL CAPS** (maintainer preference,
2026-08-19): `<PREFIX>-<BASE32 of a hash of the ULID, truncated>`, e.g.
`HS-7F3K9Q`. Crockford base32 is uppercase-canonical, so this is natural. The slug
is:

- derived deterministically from the ULID (so it needs no allocation),
- checked for collision _within the index_ at display time; on the astronomically
  rare clash, we lengthen the truncation for the newer ticket. The full ULID is
  always the real key; the slug is a convenience.

> Trade-off vs. HS1's `HS-1234`: we lose the friendly monotonic number. We gain
> offline creation, zero merge conflicts on an ID counter, and even sharding. The
> slug keeps a short human handle. **Decision (confirmed): ULID + derived all-caps
> slug.**

## 2.5 File format — Markdown + YAML frontmatter

One file per ticket, `<ulid>.md`:

```markdown
---
id: 01J9ZK3M7Q8F2N4V6X8Y0A1B2C
slug: HS-7F3K9Q
title: Fix the dashboard flicker on project switch
category: bug
priority: high
status: started
up_next: true
tags: [dashboard, ui]
blocked_by: [01J9ZK…another-ulid]
follow_ups: [{ project_id: project-id, connection_id: git-source-id, native_id: 01J9ZK…follow-up-ulid }]
# human assignment (shared; see 10-assignment-and-collaboration.md)
assignees: [alex@example.com]
review_requests: [] # e.g. [{ who: dana@example.com, kind: feedback }]
created_at: 2026-08-19T14:03:11Z
updated_at: 2026-08-19T15:20:44Z
completed_at: null
verified_at: null
# close outcome (set when the ticket is closed; see §2.6a)
closed_at: null
close_reason: null # completed | not_planned | duplicate | obsolete | works_as_designed
duplicate_of: null # exact ticket reference; required when close_reason == duplicate
# coordination (optional; omitted when unclaimed)
claimed_by: worker-1
claim_lease_expires_at: 2026-08-19T15:50:44Z
worker_label: worktree-2
claim_host: 01ARZ3NDEKTSV4RRFFQ69G5FC9 # the claiming Hot Sheet host (HS2-DQJPW0)
schema: hotsheet/v2-bounded-notes
---

<!-- hotsheet:body:begin -->

The dashboard flashes white for one frame when switching projects because the
terminal gutter paints `var(--bg)` before the theme is applied.
<!-- hotsheet:body:end -->

<!-- hotsheet:notes:begin -->

## Notes

<!-- hotsheet:note:begin 01J9ZK4A0R… created_at: 2026-08-19T15:20:44Z edited_at: 2026-08-19T15:20:44Z -->

Reproduced on macOS; root cause is the pre-theme paint.
<!-- hotsheet:note:end -->

<!-- hotsheet:note:begin 01J9ZK5B1S… kind: feedback_needed created_at: 2026-08-19T15:31:02Z edited_at: 2026-08-19T15:31:02Z -->

should the fix also cover the dashboard dedicated view?
<!-- hotsheet:note:end -->
<!-- hotsheet:notes:end -->
```

- **Frontmatter = structured fields** (validated by a schema; the guarded `schema:`
  marker versions the format and prevents stale writers from downgrading it).
- **Body = the ticket `details`** as Markdown.
- **Notes** are a `## Notes` section where **each note carries its own
  timestamp-ordered UUID (a ULID)** in a leading HTML comment. The ULID id is what
  makes note merges automatic (§2.7): two branches that each append a note produce
  two distinct, uniquely-identified blocks that union cleanly and sort by explicit
  creation time, with ULID as the stable tie-breaker. The comment keeps metadata machine-readable without cluttering
  the rendered Markdown.
- **AI thumbs feedback for a note** is a regular note whose marker carries
  `feedback_for: <source-note-ULID>`. The first line also starts
  `AI feedback for note:<source-note-ULID>: Helpful` or `Not helpful`, so existing
  records without the marker retain their link. Editing the text of a new feedback note
  preserves its marker. Deleting the source note from a Git-backed store removes its
  associated feedback notes in the same ticket write. Orphaned feedback stays visible.
- **Human edits to AI-authored notes** set `human_edited: true` after a human actor
  saves different text or changes the kind or confidence metadata (HS2-5E8Y9R). Authorship remains the original AI actor; the marker is sticky
  through later edits, reverts, reload, and Git-to-Git copy.
- **Every note has immutable `created_at` and mutable `edited_at` RFC3339 timestamps**
  in its marker. Editing changes only `edited_at`; legacy one-timestamp notes map that
  timestamp to both fields.
- **A note has a `kind`** (default `regular`), carried in the same comment
  (`kind: …`), one of **five**:
  - `regular` — an ordinary note. **Shared** (committed).
  - `feedback_needed` — a request for a human decision (HS1's `FEEDBACK NEEDED:`
    prefix, promoted to a first-class kind). **Shared** (committed).
    New requests carry `feedback_request: true`; each stays open until a regular
    reply or `No response needed` acknowledgement names its ULID in `response_to:`.
    Older notes without these markers keep their sequential interpretation.
  - `feedback_draft` — a user's half-written response to a `feedback_needed` ask.
    **Local / per-user** — it lives in the gitignored local overlay (§2.11 Tier B),
    _not_ the committed ticket file; on submit it becomes a `regular` shared note.
  - `status` — a system-generated event note (e.g. "claim expired — reclaimed",
    "QUARANTINED"). **Shared** (committed), informational for the team.
  - `activity` — a durable chronological account of meaningful work and lifecycle
    transitions. Every actual status change automatically appends an activity note;
    repeated and reversed transitions remain separate entries. Activity is timeline
    history, not the primary home for important prose: investigation conclusions,
    decisions, and recommendations belong in `regular` Markdown notes; an activity may
    briefly point to the result. **Shared**.
    Activity/status notes may also carry an optional plain-text `summary`, encoded in
    their marker as the forward-compatible `summary_hex:` token. It is the concise
    Timeline headline; the Markdown body remains the full record in Notes. Missing
    summaries are valid for old files and external providers.
    A note edit may set, keep, or clear the summary without rewriting the body;
    omission keeps it, while explicit null clears it (HS2-Q0GWXT).
    Any note may carry an optional integer `confidence` (0-100) — the author's
    self-reported completion confidence (HS2-DWTJ43) — as the forward-compatible
    `confidence: NN` marker token. The ticket's _current_ confidence is **derived at
    read time, never stored in frontmatter**: only a `completed`/`verified` ticket has
    one, and it is the newest scored note written after the latest reopen (an automatic
    transition into Not Started/Started, or a Not Working report). A score written just
    before the completion flip in the same cycle counts; an old score never survives a
    reopen. The wire ticket exposes it as `latest_confidence`; the per-note value stays
    in Notes as history. A note edit may set, keep, or clear the score
    (HS2-CY4CWC); the derived value follows automatically. GitHub Issues, GitLab, and
    Jira carry the score as a strict `Confidence: NN%` comment trailer (HS2-5YNASC) and
    bound it by the tracker's native reopen history on detail reads (HS2-N3RMTV,
    [16-external-sync-interface.md](16-external-sync-interface.md)). Any provider that
    cannot carry it reports the `note_confidence` capability as unsupported and rejects a
    score (on append or edit) explicitly.
    The `kind` drives how the UI renders a note (feedback kinds get an editor; the rest
    get the reader) — [06-clients.md](06-clients.md) §6.8.
- **Attachments** carry frontmatter metadata `{id, filename, created_at}` and store
  payloads under `attachments/<ticket-id>/<attachment-id>/<filename>`. The attachment
  ULID remains stable across rename/copy/move; `created_at` is immutable. Concurrent
  additions union by attachment id. Host-generated Finder `.DS_Store` metadata is
  ignored during legacy attachment discovery, and every opened store maintains a
  recursive `.DS_Store` ignore rule; the next committing mutation also removes metadata
  tracked by older clients from Git without deleting the local Finder files. Legacy
  payloads directly under the ticket directory
  derive a deterministic id from ticket id + filename and use the ticket's `created_at`
  (never filesystem mtime) until the next canonical ticket write persists metadata.

Why Markdown + YAML: it renders natively in every editor and on GitHub, is
trivially diffable, and separates machine fields (frontmatter) from human prose
(body). It is the format the ticket asks for in spirit — "search the text of
tickets," "draw tickets" — while staying git-merge-friendly.

All ticket-creation entry points share title shorthand normalization (HS2-CHZKR5). One
or more leading bracket groups (for example `[client] [Needs Review] Fix selection`)
become tags (`client`, `Needs-Review`) and are removed from the stored title. Existing
tags keep their order and exact duplicates are removed. Bracket-like text elsewhere in
the title remains literal. A leading `\[` escapes extraction and stores the bracket
literally. An invalid or empty leading group stops extraction, leaving that group and
the rest literal; valid groups before it remain extracted. If extraction would leave an
empty title, the complete trimmed title remains literal and no tags are extracted. Core,
CLI, MCP, server, external-provider, and browser creation all use these semantics.

## 2.6 Notes storage — the one real design fork

**Notes** (timestamped entries, appended heavily by AI tools) can be stored two
ways:

- **(A) Inline** in the ticket file, under a `## Notes` section (as above).
  _Pro:_ one file per ticket, simple, everything in one place. _Con:_ two agents
  appending notes to the same ticket concurrently can conflict on the same file
  region (though appends usually auto-merge).
- **(B) Per-note files** under `tickets/<id>/notes/<note-ulid>.md`, with the
  ticket body in `tickets/<id>/ticket.md`. _Pro:_ concurrent appends never
  conflict (each note is a new file). _Con:_ many small files, more complex.

**Decision (confirmed, 2026-08-19): (A) inline**, because the common case is one
agent per ticket at a time (the claim/lease primitive enforces this — see §2.7),
and inline keeps the store human-readable. **Each note carries a timestamp-ordered
UUID (ULID)** so appends merge automatically and order is intrinsic to the id — the
maintainer's explicit ask, and the mechanism §2.7 relies on. Revisit (B) only if
inline-append conflicts survive the merge driver in practice (they shouldn't).

## 2.6a Close reasons — why a ticket was closed

> **New for HS2** (maintainer, 2026-08-19), motivated by the collaborative nature
> of shared tickets: when someone closes a ticket, others need to know _why_ — not
> just that it's closed. Modeled on GitHub's close reasons. Build: **HS2-61**.

Three frontmatter fields record the **outcome** of a close, distinct from the
workflow `status`:

- **`close_reason`** — `completed | not_planned | duplicate | obsolete | works_as_designed`
  (extensible). `completed` = the work was done; `not_planned` = deliberately won't
  do it; `duplicate` = the same as another ticket; `obsolete` = no longer relevant;
  `works_as_designed` = the reported behavior is intended, so nothing changes (HS2-N11T22,
  the conventional "As Designed" resolution). Providers without a matching native reason map
  it to their closest equivalent (GitHub: `not_planned`). Adding a value is a pre-release
  format change (docs/19 §19.1): a reader built before it treats such a ticket as invalid,
  so restart servers and CLIs before closing tickets with it.
- **`duplicate_of`** — an exact ticket reference, **required when**
  `close_reason == duplicate`. Legacy and headless same-store writes use the target's
  globally unique ULID. Qualified writes use `@<project-id>/<connection-id>:<native-id>`
  so a repeated slug or provider-native id cannot select the wrong source. New
  checkout-scoped duplicate closes require the target to belong to that checkout
  (HS2-G0X8KH). Existing qualified cross-project references retain their forward link.
  Reverse backlinks (HS2-HEQR6E) read only the target checkout's linked sources.
  For Git sources, see the [reverse duplicate lookup](03-indexing-and-query.md#33-index-schema-sketch)
  in §3.3 (HS2-Y7W3Z4).
  Checkout registry ids are durable across an explicit `checkout relocate`, which also
  records the former root in the registry's optional `relocatedRoots` map (former root to
  checkout id), so a client that remembered the old path follows the checkout to its new
  root (HS2-86ES0B). A checkout relocated before that map existed is still followed by the
  id its first canonical root produced. An older reader ignores the map; non-Git
  source renames retain an alias chain through `checkout rename-source`. Resolution
  follows those aliases to the current connection id and rejects cycles or ambiguous
  retargeting. Git source ids remain path-derived and require a store migration instead.
- **`closed_at`** — timestamp of the close.

**Relationship to `status` (and to the status decision, HS2-24).** `close_reason`
is _metadata on a closed ticket_ that records **why**, not a replacement for the
status. It is a separate OPTIONAL field and we do **not** collapse the status set
into an open/closed axis or add a `closed` status (HS1's set stays as-is:
`not_started` / `started` / `completed` / `verified` / `backlog` / `archive` /
`deleted`, plus our `moved` tombstone). But the two are **not free to disagree** — a
`close_reason` may never sit on an _active_ status (**HS2-3XHT9P**):

- **Setting a `close_reason` settles the status.** Closing an active ticket
  (`not_started` / `started`) moves it to `completed` (stamping `completed_at`). A
  ticket already in another terminal status (`verified` / `archive` / `deleted` /
  `moved`) keeps that status. Closing a Backlog ticket keeps it in Backlog and
  records the outcome (HS2-C7917F).
- **Reopening clears the `close_reason`.** Moving a closed ticket back to an active
  status clears `close_reason` / `closed_at` / `duplicate_of`, so the invariant holds
  from both directions.

The recorded outcome makes a Backlog ticket closed even though its status stays
Backlog. In Git stores, the legacy Open filter (`--open` or `open=true`) includes
unclosed Backlog and active tickets. Both Git query paths apply it before paging.
Exact claims and automatic selection exclude tickets with a recorded outcome,
including historical Started tickets left closed by an older claim (HS2-CM8TP8).
Structured `is:open` still selects `not_started` and `started`, and
`is:closed` includes tickets with a recorded outcome as well as `completed`,
`verified`, and `archive` (HS2-C7917F). Leaving the active set clears Up Next
(HS2-55610S).

**Cooperative Git completion (HS2-RZ7DB9, HS2-7J9J01).** A canonical ticket store
can declare `managedCompletion: "cooperativeGit"` in its shared `hotsheet-store.json`.
Compatible writers then refuse ordinary Completed and Verified edits on Not Started,
Started, and Backlog tickets, and refuse ordinary closes with any reason on those
same tickets. They leave the ticket and its claim intact and report
`managed_completion_required`. Other edits and local preparation can continue offline.
Stores without the field keep ordinary completion. Enablement requires the supported
serial finalizer and verified code publication and covering CI. The policy assumes
compatible cooperative writers, and raw Git authors require trusted writer control.

`up_next: true` is valid only for `not_started` and `started`. Every store write
normalizes it off for all other statuses, update operations reapply that invariant even
when a patch only tries to set Up Next, and queries/projectors defensively ignore stale
legacy flags. Thus backlog, completed, verified, archive, deleted, and moved tickets can
never participate in the Up Next queue.

**Trash (`deleted`) lifecycle (HS2-MWDR19).** Deleting a ticket is a soft delete: the file
stays in the store with `status: deleted` and forms the built-in `trash` collection,
separate from `archive` (archived tickets and `moved` tombstones). Every status change
already records a `Status changed from X to Y` activity note, so the most recent
transition into Deleted supplies both _when_ the ticket was trashed and _what it left_.
Restoring (`ops::restore`, `POST /checkouts/{id}/tickets/{ticket}/restore`,
`hotsheet-cli restore`) moves a Trash ticket back to that prior status through the normal
update path, recording the transition; an unknown or hidden prior status restores to
`not_started`, and restoring a ticket outside Trash is a conflict. The positive whole-number
shared project setting `trash_cleanup_days` controls automatic retention and defaults to 30;
legacy files without a transition note fall back to
`updated_at`) are permanently removed with their attachments in one bounded deletion
commit (`ops::purge_trash`). Before removing them, the store commits any pending
revisions within the purge selection so index-only and uncommitted tickets remain
recoverable from Git history (HS2-8RN05P). An unfinished Git merge or rebase prevents
the purge before any selected file is removed. The server sweeps every hosted store from its background sync loop at
most every six hours. If several projects share one store, the longest configured retention
wins to prevent an earlier purge on behalf of another project. `hotsheet-cli purge-trash`
uses the active project's setting by default; `--older-than-days N` explicitly overrides it
for that run (including zero to empty Trash immediately). Purging only removes the
working-tree files: git history retains them.
Trash is the git provider's lifecycle. GitHub Issues and GitLab (HS2-DBKM89) map it onto provider-owned labels
(`status:deleted`, `deleted-from:<status>`) with the same restore, Empty Trash, and retention
behavior, and permanently deletes an issue only when the connection's credentials allow it;
otherwise the issue stays closed in Trash and Empty Trash reports it as retained
([16](16-external-sync-interface.md), GH-5). Jira (HS2-73Z1R8) maps Trash onto the single
`hotsheet-trash` label and never transitions the workflow, so Restore removes the label and
the ticket returns to its unchanged status. It permanently deletes an issue only with the Delete
Issues permission, and otherwise reports it as retained in the same way.

Up Next and priority are ordering metadata rather than substantive ticket content. A patch
whose only effective changes are `up_next` and/or `priority` preserves `updated_at`, so
starring, unstarring, or reprioritizing a ticket cannot reorder a recently-updated view. A
mixed patch that changes any other field still advances `updated_at`. Status transitions
remain substantive even when they also
clear `up_next`; an attempted requeue of an already-inactive ticket is normalized away
without changing its timestamp.

**Freeform vs. structured.** `close_reason` is the _structured_ tag (filterable,
reportable). A **note** still carries any freeform explanation ("closing — we chose
the other approach in HS-8842"), so the two compose: reason for the machine, note
for the human.

**Merge behavior (automatic).** All three fields are scalar frontmatter, so they
merge by the §2.7 rule — **newest `updated_at` wins**. If two people close the same
ticket concurrently with different reasons, the later close wins and nothing
conflicts; legacy bare-ULID `duplicate_of` references survive a move (§2.13), while
qualified references preserve the exact owning project/source identity.

**Reopening** clears `close_reason` / `closed_at` / `duplicate_of` and the prior work
cycle's `completed_at` / `verified_at` timestamps when it returns the ticket to an open
status. Completing or verifying the reopened ticket stamps fresh lifecycle timestamps.
For a ticket reopened by an older client that still carries terminal timestamps, explicitly
setting its current active status is an idempotent repair: `hotsheet edit <slug> --status
started` (or `not_started`) clears the stale terminal-only metadata without changing its
active state.

### Started phases and remote verification

`started_phase` is optional progress within `status: started`: `analyzing`,
`planning`, `working`, `initial_testing`, `integrating`, or `final_testing`.
It records the current kind of work, while a live claim records who is working now.
A claim starts the work it leases: an exact claim on a Not Started or Backlog ticket, or
claim-next on a Not Started one, moves it to Started at `analyzing` in the claim's own
write (HS2-K6KG1T); its Started and Analyzing activity notes name the claiming actor when
the caller gives one (HS2-0YMSNB). An exact claim may opt out (HS2-QZVKDV: CLI `claim --no-start`, HTTP
and MCP `start: false`): it leases a Not Started or Backlog ticket and leaves its status,
phase and activity notes unchanged, and the claim lasts through ordinary edits and release as
any other. On Backlog, an edit that leaves the ticket Backlog keeps the claim, while moving
claimed work into Backlog or closing it still ends the claim (HS2-GC7T9C); claim-next refuses
the opt-out outright. Automatic claim-next never selects Backlog (HS2-K6Q8TW);
existing Started tickets retain their phase across release, renewal, and exact reclaim.
Leaving Started clears it. Legacy Started tickets may have no phase.
A phase belongs only to Started. Recording a phase alone on a Not Started or Backlog
ticket starts it at that phase and keeps its claim (HS2-QZVKDV), so a session that reports
progress cannot leave its ticket Not Started. A phase on closed work, or beside a status
other than Started in the same edit, is refused (HTTP and MCP 400) and writes nothing,
instead of dropping the phase while reporting success. Setting `status: started` in the
same edit starts the ticket at that phase; clearing the phase stays a no-op.
An edit that ends a claim because the ticket left the active statuses says so: CLI
`edit` prints a `Released <worker>'s claim on <slug>` warning, and the HTTP (store,
checkout, and provider-connection routes) and MCP update results carry it in `warnings`;
the provider-connection route also answers a refused phase with 400 (HS2-0R7XCR). Starting a Backlog ticket keeps its holder's claim;
reopening a closed ticket still ends a stale one.
Each actual phase change while Started appends a durable activity note, including
the initial phase on claim. Repeating the same phase adds no note; leaving Started
records the status transition and clears the current phase.

After affected local checks pass and the integrated commit is pushed, a worker may
record the commit and remote CI run, set `final_testing`, and release the claim.
This lets the worker take another ticket while the run proceeds. Automatic local and
distributed claim-next selection skip final-testing tickets, even after the lease is
released; an exact claim remains available to record CI results and complete or repair
the ticket. A CI failure in the ticket's own change stays with that ticket. An
independent failure gets a prioritized follow-up bug linked from its completion note.

#### Started-phase duration estimates (HS2-YDGM04, HS2-9AP3M3)

Those phase activity notes are the only timing source; no new storage is added.
`hotsheet_ticketing::phase_timing` walks a ticket's activity notes in time order into
phase spans: a span opens on `Started phase changed from X to Y`, and closes on the
next phase change (including a change to Unspecified) or on
`Status changed from Started to …`. Reversed and repeated transitions are separate
spans; a span still open is never a duration sample.

- **Since:** `started_phase_since` on list rows and ticket details is the start of the
  still-open span when it matches the ticket's current phase (absent otherwise).
- **Estimate:** the index keeps each ticket's closed spans for all six Started phases
  (`phase_spans` table, rebuilt with the ticket row and
  invalidated by the existing change stream). List and detail responses compute the
  per-store median per phase, separately, and serve it as `started_phase_estimate_ms`
  on Started tickets in that phase once the store has at least three
  closed spans of that phase. Trashed and moved tickets do not contribute.
- **Display:** list rows, column cards, and the detail status line show a Lucide timer
  for Initial Testing and Final Testing,
  with the time left (`~6m left`) beside the phase chip, and `Soon` once the phase runs
  past its typical duration, matching claim ETA rows. A local render tick updates the
  countdown without issuing network requests. Other providers carry no store estimate.
- **Checkout timeline:** the live ticket detail carries `checkout_phase_estimate_ms`
  from the checkout's linked Git stores. Each completed, verified, or archived ticket
  with a valid completion contributes one sample per phase. Repeated closed spans in
  that phase are summed before taking the median across tickets. A corrupt file does
  not contribute once detected. The timeline falls back to the live claim's ETA
  when it has no usable project estimate (HS2-ST6RN1, HS2-9AP3M3).

#### Phase-duration report (HS2-JS7E61)

`hotsheet-cli phase-report [--since <day|instant>] [--until <day|instant>] [--json]`
measures how long completed tickets spent in each phase. It is the baseline for the
testing-cost work. It reads the same phase spans plus each ticket's `claim_history`, with
no new storage.

- **Tickets:** completed, verified, or archived tickets whose `completed_at` falls in
  `[since, until)`. A day means midnight UTC. A reopened ticket does not count.
- **Wall time:** the sum of a ticket's closed spans of a phase. Re-entered phases add up.
- **Active time:** the part of those spans covered by a live claim. A `claim` opens a
  claimed interval, and a `renew` moves its deadline. The interval ends at a `release`, at
  a takeover `claim`, or at the lease deadline, whichever comes first, so a lapsed lease
  stops counting at its deadline. A renew after expiry starts a new interval. Unclaimed and
  idle gaps are excluded.
- **Report:** per phase, the number of tickets that recorded it and the median,
  nearest-rank p75 and p90, and total of the per-ticket wall and active times. `--json`
  adds every ticket's per-phase `wall_ms`, `active_ms`, and span count.
- **Completion nudge:** when `edit --status completed` or `close --reason completed`
  completes a ticket whose phase history never recorded `working` or `initial_testing`, the
  CLI prints a reminder on stderr. Through MCP, `hotsheet_update` (status `completed`) and
  `hotsheet_close` (reason `completed`) append the same text to the response's `warnings`
  array (HS2-8N7QZ2). Tickets with no phase history, and closes for another reason, get no
  reminder.
- **Other surfaces (HS2-8N7QZ2):** the same JSON report is served by
  `GET /phase-report?since=&until=` (default store), by
  `GET /checkouts/{reference}/phase-report` (every git store the checkout links), and by the
  read-only MCP tool `hotsheet_phase_report` (optional `checkout`, `since`, `until`), with or
  without a server. A malformed bound is a `400` naming the parameter. A project's web
  statistics view shows it as the Phase durations panel ([06](06-clients.md), HS2-QYXMM7).

Run against this repository's store for 2026-09-15 to 2026-10-16, the report reproduces
the HS2-JS7E61 baseline (636 analyzing tickets at a 4.1 m median, integrating 330 at
44.8 m, final testing 164 at 21.4 m). It also shows that integrating's active median is
about 2 s: that phase is almost entirely unclaimed waiting for integration, not testing.

## 2.7 Concurrency & automatic conflict resolution

> **Maintainer requirement (2026-08-19): conflict resolution must be "almost
> entirely automatic."** This section is the design for that. It is a
> first-class goal, not a fallback — a git-backed ticket store that dumps
> `<<<<<<<` markers on the user is a failed design.

Four layers, each removing conflicts before the next has to act:

**1 — File-per-ticket isolates by construction.** Different tickets are different
files and _never_ conflict. Attachments are separate files and never conflict.
This alone removes the overwhelming majority of potential conflicts.

**2 — Claim/lease keeps a single active writer per ticket.** The coordination
primitive (carried from HS1 `src/db/claims.ts`) means at most one worker actively
edits a given ticket at a time; the write chokepoint rejects a write to a ticket
another actor holds a live lease on. So two _simultaneous_ edits to one ticket are
already the exception. See [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.7.
Moving a ticket to any terminal status automatically clears `claimed_by`,
`claim_lease_expires_at`, `claim_eta_at`, and `worker_label`, so completion cannot continue advertising
active work. Reopening a legacy terminal ticket clears stale claim metadata as well.
A `blocked_reason` never refuses a claim: an explicit claim may take a blocked ticket so its
holder can update, re-evaluate, or clear the reason, while automatic claim-next selection
skips blocked tickets (HS2-BAK4BC, [04](04-core-server-cli.md)).

**3 — A semantic git merge driver makes same-ticket merges automatic.** When two
branches _do_ touch the same ticket file (e.g. an offline edit merged against an
upstream edit), we do **not** rely on git's line-based merge. Each store installs
a custom merge driver, registered via `.gitattributes`:

```gitattributes
# in each store, written by `hotsheet init` / store registration
tickets/**/*.md merge=hotsheet-ticket
```

**Registration is local to each checkout (HS2-9TV6A2).** The committed
`.gitattributes` line is not enough on its own. A rebase or a `git merge-tree` replay
reads attributes from the trees it merges, so an upstream without `.gitattributes`
leaves every replayed ticket to Git's text merge. And Git never copies the driver
command in `.git/config` with a clone. Hot Sheet adds the attribute to the
`info/attributes` file that Git resolves for the repository and sets
`merge.hotsheet-ticket.driver` to the installed `hotsheet-cli`. Linked worktrees
share the resolved file. Each designated root keeps its own path prefix
(HS2-5XEKZ8). Neither setting is committed, so each clone registers them locally.
A sync cycle registers them before it replays or continues anything
and records that in its health (`merge_driver_repaired_at`). `init`, linking a store,
creating a standalone store, importing, and the server hosting a store register them
too. `hotsheet-cli doctor` repairs a missing or stale registration (for example a
driver command naming a removed install) instead of only reporting it. When no
runnable `hotsheet-cli` can be found, health reports `merge_driver: missing` and a
conflict's next step names the registration.

`sync --status` reads the local attributes, configuration and executable name.
A command invoking `hotsheet-migrate` reports `merge_driver: missing` in text
and JSON. A sync or `doctor` repairs that registration with `hotsheet-cli`
(HS2-TGPE3J). A store can configure another valid merge command, and Git invokes
it when a merge needs it. Store init, link and repair describe the repository-local
`merge.hotsheet-ticket.name`, `merge.hotsheet-ticket.driver`,
`merge.hotsheet-roster.name`, and `merge.hotsheet-roster.driver` settings. Linked
worktrees share these settings. Registration preserves unrelated Git configuration
and an existing valid driver command. Publishing a designated root belongs to the
enclosing repository’s normal branch workflow, which reviews the entire outgoing
history. Publishing never registers the drivers (HS2-X76TFB).

**The people roster has its own driver (HS2-WWH6Q3).** The committed `people.json`
([10](10-assignment-and-collaboration.md) §10.2) is registered the same two ways as
`people.json merge=hotsheet-roster`, whose command is `hotsheet-cli merge-driver
--roster`. It merges entries keyed by email: adds from both sides are kept, a delete on
one side of an untouched entry stays deleted, a delete against an edit keeps the edit,
and a field changed differently on both sides takes the same value on every clone (a
value over none, else the greater text). So two teammates adding people never stop a
sync. A side that is not a readable roster falls back to Git's text merge, and the
sync's conflict reason then names `people.json`, not a ticket. A store registered
before this driver existed reads `merge_driver: missing` until its next sync, store
open or `doctor` adds it.

**Line endings are byte-exact (HS2-WNPX98).** Hot Sheet writes every store file with LF.
Git must carry those bytes unchanged, whatever the user's `core.autocrlf` or `core.eol`
say. Git for Windows sets `core.autocrlf=true` system-wide, and without a pin every
replay, abort, or recovery checkout on Windows rewrote ticket files as CRLF, so a
Windows site and a macOS or Linux site read different bytes for one ticket. Each
checkout therefore carries `* -text` (or `<prefix>** -text` for a designated root, so
the enclosing code repository keeps its own rules) in Git's resolved `info/attributes`.
That file outranks the committed `.gitattributes`, `core.attributesFile`,
`core.autocrlf`, and `core.eol`, and `-text` turns off every end-of-line conversion while
leaving merges and diffs alone. It is pinned wherever the merge driver is registered,
including before each sync integration and by `doctor`. `init` and store
registration also commit `* -text` in the store's `.gitattributes`, so a plain
`git clone` is right before Hot Sheet first opens it. `-text` was chosen over
`eol=lf` or `text=auto` because it never rewrites attachment bytes or binary files.

A checkout made before the pin, or by plain Git on Windows, can hold CRLF copies of
files committed with LF. Hot Sheet checks each checkout and store prefix once,
even when another worktree installed the shared pin. It records successful
repair in the checkout's private Git directory and retries an interrupted check
(HS2-5XEKZ8). Every tracked file whose index blob
has only LF endings and whose working copy has CRLF endings (all or some) gets its CRLF
pairs turned back into LF, which is exactly the conversion the old `autocrlf` commit
applied, so pending edits keep their content. Files committed with CRLF, binary files,
and untracked files are left as they are. The sync that pins a clean pre-fix clone
commits nothing.

The driver is a **`hotsheet merge-driver` CLI subcommand** (so the merge logic is
the same core code, tested once — [04-core-server-cli.md](04-core-server-cli.md)
§4.4). Git invokes it with the base/ours/theirs versions; it performs a
**format-aware 3-way merge**:

- **Frontmatter (structured fields):** merged **field-by-field**, not line-by-line.
  - Scalars (title, status, priority, category, up_next, timestamps): if only one
    side changed a field vs. base, take that side. If both changed it, **newer
    `updated_at` wins** (last-writer-wins per field). No conflict emitted.
  - Sets (tags, `blocked_by`): **set union** of both sides (with base-relative
    delete honored — a tag removed on one side and untouched on the other stays
    removed). No conflict.
  - Claim fields use the same three-way rule as other scalars. A field changed on
    one side keeps that edit. If both sides changed the field to different values,
    the side with the newer ticket `updated_at` wins, with ties going to `ours`.
  - Claim history: **union by event ULID**, ordered by event time then ULID. Concurrent
    claim/renew/release records are all retained even when the current lease fields use
    last-writer-wins.
  - An unbound store cannot establish exact authority if a live projected lease disagrees
    with the last claim attempt or another recorded origin still holds a competing lease.
    Guarded execution, handoff and ordinary claim mutations refuse the conflict. A fresh
    claim can be acquired after the projected lease and any observed competing leases
    expire, including when a merge cleared the current owner. A configured Git-ref backend
    continues to apply its own marker and provisional policy (HS2-7JPG0A).
- **Notes:** **union by note-ULID.** Each note is uniquely identified, so appends
  from both sides are combined and sorted by creation time (`created_at`), with
  the note ULID as the stable tie-breaker. A note edited on both sides merges field
  by field against its base version (HS2-HF1H9S), as ticket scalars do: text,
  summary, confidence, `response_to`, `feedback_for`, AI feedback, and the
  classification (`kind`, `kind_explicit` and `feedback_request` together) each
  keep the side that changed them. A field both sides changed keeps the newer
  edit, `edited_at` is the newer edit, and `human_edited` is kept when either side
  set it. A link made on one clone therefore survives a text edit on the other. A
  note with no base version on both sides keeps its newest whole edit. A note added
  on only one side is kept. Deletes are
  base-relative (HS2-3154K8): a note,
  attachment or review request that base held and either side removed stays
  removed, even when the other side edited it ("delete wins"). An attachment's
  metadata and payload therefore stay deleted together. Because notes are mostly append-only with
  unique ids, this is a clean union essentially always — which is exactly why the
  maintainer asked for timestamp-ordered UUIDs on notes.
- **Body (`details` prose):** if only one side changed it, take that side. If both
  changed it, run a standard 3-way text merge on _just the body_. This is the
  **only** place a human-visible conflict can still occur — two people rewriting
  the same paragraph of one ticket's description — and it's scoped to that
  paragraph, never the structured fields or notes.

Result: the realistic conflict surface shrinks to "two humans edited the same
prose paragraph of the same ticket while both offline" — rare, and even then the
frontmatter and notes still merge cleanly around it.

**4 — The index never participates.** Whatever the merge produces, the index is
rebuilt from the merged files ([03-indexing-and-query.md](03-indexing-and-query.md)),
so it can never be a source of conflict or drift.

**Rebase/merge policy.** Stores that sync to a remote pull with rebase (or a merge)
through this driver; a worker rebases at ticket boundaries (never mid-work), the
same discipline HS1's `/hotsheet-worker` uses. The driver makes those rebases
land automatically in the common case.

**Fallback + safety.** If the driver itself errors (malformed input, an
unparseable file), it falls back to git's default text merge rather than losing
data — a conflict is surfaced, never a silent overwrite. `hotsheet doctor` flags
any store missing the `.gitattributes` registration so the automatic path can't be
silently bypassed.

**Both sides added the same ticket (HS2-QR1K8R).** When Git passes an empty base and
both versions are the same ticket (same id), neither side can have deleted anything, so
the driver merges them with no ancestor content (HS2-50ZV9P): notes, attachments,
review requests, claim history, tags, `blocked_by`, follow-ups and assignees are the
union of both sides; scalars take the newer `updated_at` (ties to ours), and two
different non-empty bodies are a body conflict, instead of the whole file conflicting.
Taking the older version as the ancestor would read everything only it carries as
deleted by the newer side and drop it silently. This is the merge a continued replay
needs when a ticket was rewritten while `git rebase` had its file out of the tree
(§2.12.3).

### 2.7.1 Ticket groups (HS2-PDSHNN, HS2-8CDFKR, HS2-9KZSD4)

A ticket may name one **group** in its optional `group` frontmatter field
([17](17-ticket-file-format.md) §17.2, §17.4). The field holds a **group id**: ten
uppercase Crockford base32 characters, random, short enough for a 50-character GitHub
label and free of spaces for Jira. A group is listed while at least one ticket outside
Trash names it, and its member count is the number of such tickets. A ticket in Trash keeps
its `group`, so restoring it puts it back, but it does not keep the group listed. A moved
tombstone is never a member. The full behavior is in
[35-ticket-groups.md](35-ticket-groups.md).

- **Group registry.** Names belong to the _project_, not the store. Each code checkout
  keeps one committed file per group, `<checkout>/.hotsheet2/groups/<id>.json` holding
  `{ "name": … }`. One file per group means two clones that each create a group merge
  without a conflict. The checkout's `.gitignore` must allow `/.hotsheet2/groups/` when it
  ignores the rest of `.hotsheet2/`; the managed block Hot Sheet writes does
  ([04](04-core-server-cli.md) §4.7.0, HS2-61ZMVA). A machine-local `.hotsheet2/groups.lock` serializes a
  find-or-create by name. A registry entry with no members is not a visible group, and no
  entry or leftover value is ever deleted automatically.
- **Names are unique without regard to case or spacing.** Setting a group by name resolves
  it through the registry to the existing group with that key, or creates an entry. A rename
  to the name of another listed group is refused; a change of only case or spacing is
  allowed. Every surface resolves through `hotsheet_ticketing::groups`.
- **Many-to-many.** A store linked by several projects gets its names from each project's
  registry. An id the project's registry does not name is shown under the placeholder
  `Group <id>` and never dropped; a rename gives it a name in this project. A store or
  connection addressed without a checkout (the default-store and `/stores` routes,
  `hotsheet-cli -C <store>` outside a linked checkout) has no registry: it lists ids under
  placeholders, accepts only ids, and refuses create, rename, and migrate.
- **Namespace.** A project that links several Git stores shares one namespace across them:
  the server's checkout routes and the serverless MCP checkout paths list, resolve, rename,
  ungroup, merge, and migrate across every linked Git store.
- **Rename** is one registry edit and touches no ticket on any source. **Ungroup** and
  **merge** rewrite every member, tickets in Trash included, in one locked write and one
  commit per store (`FsStore::write_ticket_changes_committing`); a failed write restores
  the tickets already rewritten.
- **Legacy names and migration.** Before HS2-9KZSD4 the field held the display name. A
  value that is not id-shaped is read as such a _legacy name_: it is listed under its own
  name (flagged `legacy`) and matched by name, and a rename gives it a registry id. The
  explicit, idempotent `hotsheet-cli group migrate` (or `POST
/checkouts/{reference}/groups/migrate`) creates one registry entry per distinct name key
  (reusing an existing entry with that key) and rewrites every legacy value to its id; a
  rerun changes nothing. Reads never migrate silently ([19](19-format-compatibility.md)
  §19.1).
- **Not a content edit.** Like `up_next` and `priority`, a group change does not bump
  `updated_at`.
- **Merge of clones.** `group` is a last-writer-wins scalar in the semantic merge (layer 3
  above), now holding an id: when two clones choose different groups, the side with the
  newer `updated_at` wins and the ticket ends in exactly one group. Two clones that each
  create the same _name_ leave two ids; both are listed, flagged `duplicate`, until a
  group merge moves one id's members onto the other.
- **Copy and move.** A same-provider copy or move carries the group. A cross-provider copy
  carries a group id only to a destination with the `groups` capability and otherwise
  drops it; a legacy name is not carried
  ([16](16-external-sync-interface.md) §16.4).

### 2.7.2 Milestone links and due dates (HS2-A820C1)

A ticket may name one **milestone** in its optional `milestone` frontmatter field and carry
its own **due date** in `due_on` ([17](17-ticket-file-format.md) §17.2, §17.4). Milestones
are not tickets: they are files in the project's milestone registry
(`<checkout>/.hotsheet2/milestones/<id>.json`, [38](38-milestones.md) §38.2), committed and
published like the group registry.

- **Resolution.** A checkout route, the CLI inside a linked checkout, and the MCP checkout
  paths accept a milestone id or title and resolve it through the registry
  (`hotsheet_ticketing::milestone_project::resolve_link`); an unknown title is refused
  (`milestone_not_found`), so a link never creates a milestone, and a duplicated title
  needs the id (`milestone_ambiguous`). A store or connection without a checkout accepts
  only ids (`milestone_registry_required`).
- **Unknown ids are kept.** An id the reading project's registry does not name is listed
  as `Milestone <id>` with `state: unknown` and its members, never dropped.
- **Not a content edit.** Like `group`, a milestone or due-date change does not bump
  `updated_at`.
- **Merge of clones.** Both are last-writer-wins scalars in the semantic merge.
- **Capabilities.** The Git provider reports `milestones` and `due_dates`; GitHub, GitLab
  and Jira report neither and refuse such a write before any request until HS2-6BKPP6.
  A copy or move carries both only to a destination with the capability, and names any
  dropped field in the outcome's `dropped_fields` ([16](16-external-sync-interface.md)
  §16.4).
- **Member rewrites.** Delete Milestone… clears the link from every member and Move Open
  Tickets to… relinks the unfinished ones, each as one locked write and one commit per
  store (`FsStore::write_ticket_changes_committing`).

## 2.8 Where a project's default store lives

Two supported shapes — **both are git repos** (§2.1):

1. **In-repo:** `.hotsheet2/tickets/` inside the project's existing git repo —
   tickets versioned alongside code. The default store is committed; `local`
   stores are gitignored.
2. **Standalone:** a dedicated tickets repo at any path, referenced by absolute
   path. Good for a tickets-only repo shared across several code repos, or a
   private tickets repo separate from public code.

`hotsheet init` initializes the path selected by `-C` (the current directory by default).
`hotsheet init --standalone [--at <path>] [--remote <url>]` is the one-shot recommended
flow for an active code project: it creates a new store (by default under
`${HOTSHEET_HOME:-~/.hotsheet2}/stores/<project>/`), **runs `git init`**, installs the
merge driver (§2.7), optionally adds `origin`, then writes the project's gitignored
`.hotsheet2/store` link. It refuses to overwrite an existing destination; use `hotsheet
link <store>` to adopt one. A local-only store is a perfectly normal repo that simply has
no remote added. Plain `init` stays non-interactive and backward-compatible; onboarding
clients may present the two shapes as a choice.

**Recommended default — standalone for actively-developed projects** (maintainer,
2026-08-21, HS2-5CXKZ0): for a project under active development, the **standalone**
tickets repo (option 2) is the recommended default, **not** in-repo and **not** a
submodule. Ticket updates churn aggressively and _independently_ of code commits, so
co-locating them pollutes the code repo's history, branches, and CI; a submodule just
re-introduces that churn as pinned-SHA bumps (plus submodule pain). **In-repo** stays
a fine choice for **low-churn** projects or where tight ticket↔PR coupling is wanted.
Because a standalone store lives at a machine-specific path, the code↔ticket link is
recorded **by commit SHA on the tickets** (not by co-location), and the tool config
that references the store path (`.mcp.json`, the hooks command) is per-machine.

**Finding the store without `-C`** (HS2-5CXKZ0/HS2-77YTS1): a code repo can point at its
standalone store with `hotsheet-cli link <store>`, which writes a **gitignored**
`.hotsheet2/store` file (managed `.gitignore` block, [04](04-core-server-cli.md) §4.7.0) holding the store's absolute path. Any later `hotsheet-cli`
run inside that repo resolves the store automatically: an explicit `-C` wins, else
`$HOTSHEET_STORE`, else the nearest `.hotsheet2/store` walking up from the cwd, with
read-only fallback to the legacy `.hotsheet/store` location.

**Relinking a project** (HS2-FVWKJC): a checkout can link several stores, but its
`.hotsheet2/store` link names exactly one of them. The machine checkout registry records,
per checkout, which linked Git source the link named (`linkSources`, outside the checkout
record like `sourceAliases`; an older reader ignores it). When any project open or
`setup --refresh` sees the link name a different initialized ticket store, that one
link-derived source is replaced by the newly linked store, and the default moves with it
when it was the default. Explicitly linked extra stores and external providers stay.
Relinking back to an earlier store replaces again, and repeated opens are idempotent.
A missing, empty, or dangling link changes nothing. A registry written before the record
existed treats a sole Git source as the link-derived one; with several Git sources nothing
is guessed and the newly linked store is added. An explicit full source set is never
rewritten by the link. The rule lives in the registry, so the headless CLI setup and the
server open cannot disagree. A
standalone store also wants **aggressive auto commit+push** so its independent churn
propagates without manual git — the ticket write auto-commit + the server's
background sync loop cover this (§2.12).

Hot Sheet 2 itself uses this shape: its tickets live in the standalone repo
`Small-Tale/hotsheet-2.hs2`, migrated off HS1.

## 2.9 What we drop from HS1 storage

- The embedded Postgres cluster, the `template1` pin, tiered snapshots, backups,
  the repair/restore subsystem, cluster eviction, and DB lock recycling-PID
  guards — **all gone.** Git history + rebuildable index replaces every one of
  them.
- The central `ticket_seq` sequence — replaced by ULIDs (§2.4).
- Settings-in-DB — settings are JSON files (as HS1 already largely moved to).

## 2.11 Shared vs. local data — what's committed, what stays per-user

> **Maintainer question (2026-08-19):** _"what goes into stored tickets and if
> anything is local-only — and if it is, is it still stored on disk (a gitignored
> file) or only in the db?"_ This section answers it. Tracked: HS2-21.

Not everything about a ticket is shared. A shared git store is seen by every
teammate, so **per-user or per-machine** facts must not be committed into the
ticket file (my read state is not your read state). Three tiers:

**Tier A — Shared (committed in the ticket file).** The ticket itself:
`title`, `details` (body), `category`, `priority`, `status`, `up_next`, `tags`,
`notes`, `blocked_by`, **`assignees` + assignment requests**
([10-assignment-and-collaboration.md](10-assignment-and-collaboration.md)),
`attachments`, and the shared timestamps (`created_at`, `updated_at`,
`completed_at`, `verified_at`). Coordination `claim_*` fields are shared too. The current
lease fields _are_ the distributed-work signal and expire so they never wedge anything;
`claim_history` is durable append-only telemetry.

**Tier B — Local (per-user / per-machine, NOT committed, but ON DISK).** Facts that
differ per person or per device:

- **Read tracking** (`last_read_at` / unread state) — inherently per-user.
- **Feedback drafts** (HS1's `feedback_drafts`) — a half-written response is yours.
- **UI / view state** that is per-machine (last view, scroll, drawer state).
- **Machine-local preferences** (per-device settings — HS1's `settings.local.json`).

**Where Tier B lives — the rule: on disk, gitignored, index is only a cache.**
Each kind has one home (HS2-AWTHJE). Ticket read state uses the store overlay below.
Feedback drafts and UI/view state belong to the client that shows them: the web client's
workspace session (`clients/web/src/workspace-session.ts`: `feedbackReplies`,
`feedbackDraft`, views and layout), persisted on desktop through native app-data storage
and in a browser through its local storage, with staged attachment bytes in the desktop
and browser draft-file stores (HS2-791W19). The CLI and MCP never write a
`feedback_draft` note, so no shared file can carry one. Machine-local preferences live in
`settings.local.json`.
Local ticket overlays live under `<store>/local/`. Read state lives in
`local/reads.json`, keyed by ticket ULID. The store's `.gitignore` includes
`local/`, while the ticket files stay committed. This follows the cardinal principle
([00-vision-and-principles.md](00-vision-and-principles.md) §0.4): **everything
reconstructs from disk.** If local data lived _only_ in the SQLite index and the
index is disposable, a rebuild would lose it — so local data is on disk, and the
index caches it exactly as it caches the shared ticket fields. **The DB/index is
never the sole home of any durable data**, shared or local. (Truly ephemeral,
recomputable state — an in-flight busy timer — may stay in memory; that's not
durable data.)

**Tier C — Local-only _stores_.** A whole store with `visibility: local` (§2.2) is
the "single-user, local-only tickets" case. It is **still a git repo, just with no
remote** (§2.1) — its ticket files are committed and versioned locally, and are
gitignored from the _project_ repo (or kept as a separate repo) so they're never
shared. That's different from Tier B: Tier C is entire tickets that are private
(but fully git-versioned); Tier B is per-user _slivers_ of otherwise-shared tickets
that are deliberately kept out of git entirely.

**The precise field-by-field classification (HS2-21).** Every ticket-related datum
maps to exactly one tier:

| Datum                                                                                                                                                            | Tier                     | Home                                                                                                                                                   |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `title` · `details` · `category` · `priority` · `status` · `up_next` · `tags` · `blocked_by` · `blocked_reason` · `group`                                        | A (shared)               | committed ticket frontmatter/body                                                                                                                      |
| `notes` (kind `regular` / `feedback_needed` / `status`)                                                                                                          | A (shared)               | committed `## Notes`                                                                                                                                   |
| `assignees` · `review_requests` · `external`                                                                                                                     | A (shared)               | committed frontmatter                                                                                                                                  |
| `attachments`                                                                                                                                                    | A (shared)               | committed `attachments/<ticket-id>/<attachment-id>/<filename>`                                                                                         |
| `created_at` · `updated_at` · `completed_at` · `verified_at` · close/move fields (`closed_at` · `close_reason` · `duplicate_of` · `moved_to_store` · `moved_at`) | A (shared)               | committed frontmatter                                                                                                                                  |
| `claimed_by` · `claim_lease_expires_at` · `claim_eta_at` · `worker_label` · `claim_host`                                                                         | A (shared, but expiring) | committed frontmatter — a stale lease is reclaimable, never wedges                                                                                     |
| `claim_count` · `claim_history`                                                                                                                                  | A (shared, durable)      | committed frontmatter — append-only lifecycle telemetry survives release, expiry, handoff, and repeated claims                                         |
| **read state** (`last_read_at` / unread)                                                                                                                         | **B (local)**            | `local/reads.json` (gitignored), keyed by ULID                                                                                                         |
| **feedback drafts** (notes of kind `feedback_draft`)                                                                                                             | **B (local)**            | the client's workspace session (`feedbackReplies`, `feedbackDraft`); never written by CLI or MCP — HS2-AWTHJE                                          |
| **UI / view state** (last view, scroll, drawer)                                                                                                                  | **B (local)**            | the client's workspace session and display preferences — HS2-AWTHJE                                                                                    |
| **machine preferences**                                                                                                                                          | **B (local)**            | `<project-root>/.hotsheet2/settings.local.json` (gitignored, `Scope::Local`); unlike ticket overlays, project settings are not owned by a ticket store |
| a whole `visibility: local` store                                                                                                                                | C                        | its own git repo, no remote, gitignored from the project                                                                                               |

**Built (HS2-21):** the Tier B **overlay mechanism** — `ticketing::LocalOverlay`
reads/writes gitignored files under `<store>/local/` (adding `local/` to
`.gitignore` on first write), durable on disk so an index rebuild reconstructs it.
Its first consumer is **read tracking** (`local/reads.json`; `hotsheet read <slug>`
marks read, `hotsheet ls` shows an unread `●`). Feedback drafts and UI/view state stay
client-owned rather than moving into the overlay, and machine preferences keep
`settings.local.json` (maintainer decision on **HS2-AWTHJE**, 2026-12-17).

### 2.11.1 One provider configuration per machine (HS2-1M8E9D, HS2-7QPJ05)

External provider connections (GitHub, GitLab, Jira; see
[16](16-external-sync-interface.md)) are machine-local. They hold keychain references, a
signed-in account, and endpoint operations that name this machine's checkouts. The orphan
cleanup that removes a record no checkout links reads only this machine's
`checkouts.json`. When these connections were shared through the store's history, one
machine's cleanup could delete another machine's sources.

- **Where it lives.** There is one registry per machine, `${HOTSHEET_HOME}/providers.json`,
  with its lasting `providers.json.lock` and staged `.providers-*.tmp` siblings.
  - Every store and project on the machine shares it. The desktop host serves the
    metadata-only anchor `server-bootstrap.hs2`, and a `hotsheet-cli` run inside any project
    resolves that project's store, yet both read and write the same file. So a source
    connected in the app is visible to `hotsheet-cli providers`, and the reverse holds too.
  - Connection ids are already machine-scoped in `checkouts.json`.
  - Two machines that share a store (the sites model of [26](26-orchestration-projects.md))
    each keep their own registry, and neither can change or delete the other's.
  - The maintainer chose this model over keying the file by store identity (HS2-7QPJ05).
- **How readers find it.**
  - Every server route, CLI command, MCP tool, and coordination watcher resolves the
    registry through `ProviderConfigRegistry::for_store` (or the server's
    `AppState::provider_config`, or setup's machine registry). None of them joins a path to
    the store root.
  - Resolving through a store first runs any pending migration.
  - A `-C` host-configuration directory that is not a store keeps its `providers.json`
    beside it, as before. Hot Sheet never syncs such a directory.
- **Migration.** Two older layouts merge into the registry once per store identity
  (`instanceId`, §2.3). A legacy store without an `instanceId` is assigned one through the
  existing idempotent identity path.
  - HS2-1M8E9D's per-store copies, `${HOTSHEET_HOME}/stores/<instanceId>/providers.json`,
    all merge on the first resolve that finds them, in `instanceId` order.
  - The resolved store also merges when it has no per-store copy. Its source is the
    store-root `providers.json` working file when present. Otherwise, in a Git store, it is
    the last committed version in history, for a machine whose older client lost its working
    file when it pulled the untrack. A store with neither is recorded as empty.
  - The ledger `${HOTSHEET_HOME}/providers.migration.json` records each merged identity and
    its source. A merged identity is never merged again, so a removed connection stays
    removed, and a later change to a legacy file has no effect.
  - The migration runs under the configuration lock. Its fast path reads the ledger and
    lists `stores/` without the lock.
- **Conflicts.** Merging is by connection id and never replaces an entry the registry
  already holds, so the earliest merged store wins:
  - An identical record, ignoring the default flag, is skipped.
  - A different record with the same id is a `conflict`. The registry keeps its entry, and
    the ledger keeps the dropped record verbatim with a warning.
  - `default` is now machine-wide. A second default connection is merged without its flag,
    and a `default_cleared` warning is recorded.
  - A source that cannot be read, parsed, or validated is skipped with an `invalid_source`
    warning. It never blocks other stores, and the next resolve tries it again.
  - Each warning is recorded once and printed to standard error (the server logs it) the
    first time it is recorded.
- **Failure safety.**
  - A registry or ledger that does not parse fails the resolve. It is never overwritten:
    forgetting the ledger would bring back removed connections. Removing the ledger
    deliberately merges every legacy copy again.
  - The registry is written before the ledger. A crash between the two writes merges
    identical records again, which changes nothing.
  - Source files are never changed or removed.
- **Untracking.** The managed `.gitignore` lists `providers.json`. Sync and repository-wide
  commits remove it from the index only, and sync merges it into the machine registry
  first. When an older client's commit changed the file, the replay (or the `git rebase`
  fallback) resolves a conflict confined to these machine-local root files by keeping the
  file untracked, so a new client never stops in `Conflict`.
- **Rollback.** Every legacy file stays on disk as the snapshot taken at migration time, and
  an older build reads it again after a downgrade. Changes made after the upgrade live only
  in the machine registry. To keep them, copy the relevant entries into the older layout
  before downgrading.
- **Mixed versions.**
  - An older client on another machine that pulls the untrack commit loses its working
    file. Upgrading it restores the configuration from history.
  - If that older client changed the file after the untrack reached it, its own sync reports
    a conflict until it is upgraded, so upgrade every machine that shares a store.
  - A per-store copy that an older build writes on this machine after its identity was
    merged is ignored.
- **Headless.** The migration runs inside the shared resolver, so `hotsheet-cli providers`
  (which prints the configuration path), the server, the desktop host, setup, and MCP
  behave identically.

## 2.12 Automatic repo syncing — aggressive, hands-off

> **Maintainer requirement (2026-08-19):** _"syncing of the tickets repo should be
> entirely / almost entirely automatic. Fetching, pushing, rebasing/merging should
> all be done by Hot Sheet fairly aggressively. Users CAN do these things
> themselves, but that should almost never be required."_ Tracked: HS2-19.

For every store with `sync.mode: git-remote`, Hot Sheet runs a **background sync
engine** so the user effectively never runs git by hand:

- **Fetch** aggressively — on a short interval _and_ event-driven (on focus, after
  a local change, on reconnect).
- **Integrate** incoming changes by rebase/merge **through the semantic merge
  driver** (§2.7), so pulls land automatically. Because merges are automatic
  (§2.7) this is safe to do without asking.
- **Commit** local ticket edits automatically (a Hot Sheet edit writes the file and
  commits it — the user doesn't stage/commit tickets manually).
  Concurrent Git index/ref lock collisions retry the complete local stage/check/commit
  transaction up to 20 times with capped backoff (4.375 seconds of total retry waits).
  Hot Sheet writers also hold an OS-backed, per-Git-directory lock during each complete
  stage/check/commit attempt, so one writer cannot replace the shared index between
  another writer's stage and no-op check. The lock releases before retry backoff and
  automatically on process exit. Retrying rechecks for an already-committed no-op and
  preserves path-scoped commits. The sync cycle holds the same lock for its local Git
  steps — the stray-change commit and the replay (re-committing any write that landed
  during fetch first) — while fetch and push run unlocked, so a sync pass never
  collides with a concurrent autocommit on `index.lock` and a slow remote never blocks
  local writes (HS2-V454FB). The replay itself never runs in the working tree, and an
  autocommit never commits while a rebase or merge is unfinished (§2.12.3, HS2-QR1K8R).
  Hot Sheet never deletes another process's Git lock; sync only moves aside one it
  proves stale (§2.12.2, HS2-T0V269). Exhausted contention or any
  other Git failure warns while preserving the successful ticket write; network
  publication remains asynchronous (HS2-C71XN1).
- **Push** automatically after local commits, with backoff + retry on failure. A
  local write wakes the background loop for an immediate pass while the remote is
  healthy; while the loop is backed off for an offline remote (doubling from 60 s to a
  300 s cap), writes are coalesced into the backoff-deadline pass and never reset the
  backoff (HS2-2YSMCW).
- **A lost push race is retried at once (HS2-R2BC3N).** When another machine publishes
  between a cycle's fetch and its push, the remote refuses the push (`fetch first`,
  `non-fast-forward`, `stale info`, or a stale old value on the remote ref). That is a
  normal conflict in a shared store, not an outage: the cycle fetches, integrates and
  pushes again within the same pass, up to four more times. Before each retry it pauses
  for an equal-jitter delay over a doubling window (100–200 ms, then 200–400 ms, and so
  on, capped at 800–1600 ms) so racers that lost together spread out. An attempt
  usually loses to a push that landed, so a few machines publishing at once normally
  all publish in one pass. Only when every attempt loses does the cycle end
  `push_raced`. The loop never backs off for it: it runs the next regular pass 2 s
  later, up to three passes in a row, then keeps the base interval. While another store has the loop backed off, the
  backoff stands. A real outage during a retry (the retry's fetch or push cannot reach
  the remote) ends the cycle `offline` with the usual backoff. This keeps a peer's claim
  release from reaching the shared remote a backoff late, which held paired machines'
  handoffs back.
- **A fetch that loses a local ref race is retried too (HS2-ZJQYZH).** Another Git
  process in the same clone can move the remote-tracking branch between a fetch reading
  it and updating it; a headless write's background `git push` does this when it
  publishes. Git then fails the fetch with
  `cannot lock ref '<ref>': is at <a> but expected <b>`. The remote answered, so this is
  not an outage: the cycle retries the fetch within the same bounded loop as a lost push
  race and, if every attempt loses, ends `push_raced` with a fetch-race reason and no
  failure counted. A lock file that is still present stays `blocked` (§2.12.2).
- **A lock another local Git process releases at once is a race too (HS2-8BSDBA).** A
  headless write's background `git push` also holds the remote-tracking ref's lock
  file while it updates that ref. A fetch or push that meets it fails with
  `Unable to create '<...>.lock': File exists` once Git's own short lock retry
  (`core.filesRefLockTimeout`) ends. When every lock file the step's output names is
  gone within one second, the cycle treats it as a local race: it retries within the
  same bounded loop and, if every attempt meets such a lock, ends `push_raced` with a
  lock-race reason and no failure counted. A lock that is still present after that
  window stays `blocked`; the next pass's pre-check recovers it when it is provably
  stale (HS2-T0V269).
- **Registered stores and headless writes (HS2-D9ZGAE).** The machine host's loop
  syncs every hosted store and also every Git store linked to a registered checkout,
  whether or not a client has opened that project since the host started. It reads
  only the checkout registry and never opens the project. Those stores announce
  nothing to clients, but each cycle still records durable sync health. A headless
  write (`hotsheet-cli`) commits locally and starts its own best-effort `git push`,
  which cannot fetch or rebase. After each command, the CLI therefore sends an
  authenticated `POST /sync/kick` with the store's absolute path for every store it
  committed to. It finds the host through the same discovery as other CLI commands,
  under `HOTSHEET_HOME`, and then asks every other live host recorded there until one
  accepts (HS2-MHX1BH): a host started with `hotsheet-cli serve -C <another store>`
  syncs the stores of its registered checkouts too, though its instance record names
  only its own store. The host accepts only a hosted or registered store (`202`);
  otherwise it returns `404 store_not_registered`, or `503 sync_not_running` when it
  runs no sync loop. An accepted kick runs one prompt pass over just the kicked
  stores. Kicks in one burst coalesce into one pass. A kicked pass leaves the regular
  pass's deadline unchanged, and a kick that arrives when that pass is due joins it.
  A kicked pass that finds its remote unreachable backs the loop off like a regular
  pass. While backed off, kicks wait for the deadline pass. No kick adds a timer or a
  poll. An accepted kick also announces the store's current sync health at once as a
  `ticket_store_sync` event, so open clients re-read it even while the loop is backed
  off. `hotsheet-cli sync` kicks the host for the store it just synced itself, so after
  a person fixes a refused push and runs it, the "not publishing" strip clears
  promptly instead of at the next deadline pass (HS2-PQ7K4T). If no host accepts the kick, the CLI prints on stderr that the commits may be
  local only and names `hotsheet-cli -C <store> sync`. The serverless MCP backend
  (`hotsheet-mcp --path`) does the same after each tool call that committed to a store
  (HS2-4BG2QN). It reports a missing or refusing host as an extra text item in the tool
  result with that local-only notice, and the call still succeeds.
- **Offline-tolerant:** when the remote is unreachable, keep working locally and
  reconcile on reconnect; never block a local edit on the network.
- **Surface a conflict only when the driver genuinely cannot resolve** (the rare
  same-paragraph body case, §2.7) — otherwise sync is invisible.
- **Coordinates with the watcher/index** ([03](03-indexing-and-query.md) §3.4): a
  sync that moves HEAD triggers the git-diff-aware incremental reindex, so the UI
  reflects pulled changes live.

Manual `git`/`hotsheet sync` remains available (power users, debugging, or an
explicit "sync now"), but the default posture is **hands-off**. A `local-only`
store skips only the _remote_ half — there's no remote to fetch/push — but Hot
Sheet **still auto-commits its edits locally**, so it keeps full git history and
the merge driver still governs any local branch merges. Detailed design +
cadence/backoff: HS2-19.

### 2.12.1 Git subprocesses target only the store they name

Every `git` process Hot Sheet starts — commits, sync, claims, repository status, code
review, init, and test fixtures — is built by one constructor,
`hotsheet_ticketing::git::command()` (or `command_in(dir)`, which also pins the working
directory and `-C`). It removes every inherited repository-locating variable before
naming the store explicitly: exactly the set `git rev-parse --local-env-vars` prints
(`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`,
`GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_COMMON_DIR`, `GIT_CONFIG_PARAMETERS`, ...) plus
`GIT_NAMESPACE`, `GIT_CEILING_DIRECTORIES`, `GIT_DISCOVERY_ACROSS_FILESYSTEM`, and
`GIT_QUARANTINE_PATH`. Identity (`GIT_AUTHOR_*`, `GIT_COMMITTER_*`) and global-config
selection stay inherited.

So `hotsheet-cli` or the server started from a git hook, `git rebase --exec`, or
`git bisect run` still writes only to its own store, never to the calling repository.
In particular, `git init --bare <path>` cannot reinitialize the inherited repository as
bare (HS2-RRD417). A source-scan test rejects any bare git `Command` under `crates/`
outside that constructor. Web test helpers that spawn Hot Sheet binaries or git
(`clients/web/tests/real-ticket-server.ts`, `clients/web/scripts/scale-stress.mjs`)
strip the same list through `clients/web/scripts/repository-env.mjs`.

The constructor also sets `GIT_OPTIONAL_LOCKS=0` (HS2-NM6E27). A plain `git status` or
`git diff` otherwise takes `index.lock` for a moment to refresh the index's stat cache.
A commit that runs in the same repository during that moment, such as the group registry
publisher or a ticket-store autocommit, then fails with `Unable to create
'.../index.lock': File exists`. Hot Sheet's reads never need that refresh. Its writes
still take Git's mandatory locks, and Hot Sheet's own commits in one repository serialize
on the shared Git transaction lock.

The constructor also gives Git an empty stdin (HS2-GN4X0B). A caller that feeds Git data
sets its own pipe. On Windows, a child that inherits a pipe its parent has a read pending
on blocks while it starts: Git for Windows and its MSYS `sh` query their standard handles,
and I/O on a synchronous pipe is serialized. A server started with `--exit-on-stdin-eof`
keeps such a read pending, so its `git diff --cached --quiet` (run with an inherited stdin)
never returned, and the store's sync health stayed `pending` with no cycle finished.
`hotsheet-mcp` reads JSON-RPC from stdin and had the same exposure.

The repository's own Node scripts and test fixtures do the same (HS2-KKDZF4). A linked
worktree's `pre-push` hook runs `scripts/check.sh` with an absolute `GIT_DIR`, and
`pre-commit` adds `GIT_INDEX_FILE`. A fixture's `git -C <tmp> commit` started with them
once committed into the calling worktree and ran its hooks, and a fixture `git init --bare`
set `core.bare = true` in the shared config. `scripts/local-gate.mjs` now removes the list
from its own environment before any stage starts. Every git-spawning file under `scripts/`,
`clients/web/scripts/`, `clients/web/tests/`, and `migrator/` passes
`withoutGitRepositoryEnv(process.env)`. `scripts/repository-env-isolation.test.mjs` scans
those spawns and runs real fixtures under a hook-style environment aimed at a sentinel
repository, which must stay byte-identical.

The web client's production Node code does the same (HS2-T1H6NP). Every child process in
`clients/web/src` (the dev bridge's git runner, store init, server launch, reveal and
folder-chooser helpers, the HS1 backup git calls, and the
migration job and lock runners) spawns through `clients/web/src/child-process.ts`. Its
`spawn`, `spawnSync`, and `execFileAsync` wrappers always remove the same list from the
passed or inherited environment. ESLint forbids importing `node:child_process` anywhere
else under `src/`, and a unit test keeps the list in parity with the Rust and test-helper
lists.

The same rule covers every process Hot Sheet launches for people and agents
(HS2-J79CZF; the maintainer chose stripping everywhere, with no opt-out setting). AI
tools, configured commands, the terminal broker, external apps, `hotsheet-cli launch`,
and the CLI's server launch start from `hotsheet_ticketing::git::launch(program)`, which
removes the same list while keeping explicit `.env(...)` values. PTY shells drop it
through `hotsheet_terminals::env::scrub_env`, whose copy of the list is parity-tested
against the ticketing source. A source scan forbids a bare `Command::new` in the
production code of `hotsheet-aitools`, `hotsheet-server`, `hotsheet-cli`, and
`hotsheet-terminals` (only signal helpers such as `kill` are exempt). A user who wants a
hook's `GIT_DIR` inside a terminal can export it in that shell.

### 2.12.2 Sync health, publication failures, and recovery

A saved ticket is local until a sync publishes it. Hot Sheet records every remote-backed
sync cycle so the app and the CLI can say when publication has stopped and why
(HS2-ADHFKZ). The record lives in the store's private Git directory
(`<git-dir>/hotsheet-sync-health.json`). It is never tracked, is shared by the CLI and
every server on the machine, and survives restarts. It holds timestamps, commit ids,
counts, object paths and sizes, and Git's rejection lines with remote URLs removed.
It never holds credentials or ticket or attachment content.

Each cycle ends in one state:

| State                       | Meaning                                                                                                                 | Retry                                |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------- | ------------------------------------ |
| `no_remote`                 | Local-only store, or a designated root whose code repository publishes (HS2-V6JEBR)                                     | none                                 |
| `pending`                   | A remote exists and no outcome applies yet                                                                              | next pass                            |
| `up_to_date` / `synced`     | The remote has every local commit                                                                                       | base cadence                         |
| `offline`                   | Fetch or push could not reach the remote, or authentication failed                                                      | exponential backoff                  |
| `push_raced`                | Every push (HS2-R2BC3N) or fetch (HS2-ZJQYZH, HS2-8BSDBA) of the cycle lost a local or remote race; the remote answered | 2 s, three times, then base cadence  |
| `rejected`                  | The remote refused the push (hook, branch protection, or a file over the host's size limit)                             | exponential backoff; needs a repair  |
| `conflict`                  | A ticket body changed on both sides and the merge driver could not resolve it                                           | not replayed for the same divergence |
| `blocked`                   | A Git lock file in the store stopped a local step (HS2-6ACT5Y); nothing was merged                                      | exponential backoff                  |
| `rebase_in_progress`        | An unfinished rebase or merge in the store needs a decision (§2.12.3)                                                   | none until finished or aborted       |
| `history_recovery_required` | A compaction rewrite replaced the remote; recover first (HS2-RFJ1GN)                                                    | none until recovered                 |

The rules:

- **A refusal is not an outage.** Git's explicit refusal markers (`[remote rejected]`,
  `pre-receive hook declined`, GitHub's `GH001` large-file error) make a cycle
  `rejected`. A non-fast-forward or `fetch first` race is retried within the cycle and
  ends `push_raced` only when every attempt lost, because a re-fetch fixes it. It is not
  a failure: it neither counts toward `consecutive_failures` nor records a success. A
  rejection scans the unpublished commits once and names every
  blob over the remote's file limit (GitHub's 100 MiB) by path and size. Local commits
  are kept.
- **A lock is not a conflict or an outage (HS2-6ACT5Y).** Git serializes writers with
  `<name>.lock` files, and a crashed or killed Git process leaves its lock behind. Every
  later step that needs the file fails with `Unable to create '<path>.lock': File
exists`. Before any Git step a cycle checks for the locks it needs (`index.lock`,
  `HEAD.lock`, the branch's ref lock, and its remote-tracking ref lock), looking again a
  few times over 300 ms so a command that runs beside sync does not fail the pass. A
  held lock makes the cycle `blocked` before it commits, fetches, or replays, so a
  stale lock never stops a rebase half-way. A lock another process takes during the
  cycle is read from the failed step's output (the local commit, fetch, branch update,
  rebase, or push) and is also `blocked`. The remote's own locks (`remote:` lines) are
  not. A rebase a lock interrupts is never aborted, because an abort that cannot lock
  the branch detaches `HEAD`; a later cycle continues it once the lock is gone. The
  reason names each lock file (store-relative when inside the store) and its age.
  A store- or repository-relative path in any shown or exchanged text (sync and lock
  reasons, stale-lock recovery, setup plans and labels, AI-help store references) uses
  `/` on every platform, as Git prints it: `.git/index.lock`, never `.git\index.lock`
  (`hotsheet_ticketing::slash_path`, HS2-T6YXN0). Absolute paths and filesystem access
  keep the platform's form. A
  recorded `blocked` outranks a live unfinished rebase in the health read, because that
  rebase cannot continue until the lock is gone.
- **A provably stale lock is moved aside, never deleted (HS2-T0V269).** The file looks
  the same whether its owner crashed or still runs, and removing a live process's lock
  can corrupt the index or a ref, so the pre-check moves a held lock only with proof
  that it is abandoned. All three must hold:
  1. The lock file is at least 10 minutes old.
  2. No process has a file open under the store's Git directory or its common Git
     directory. Hot Sheet's own `hotsheet-*.lock` coordination files do not count: the
     cycle holds the Git transaction lock, so no other Hot Sheet Git transaction runs.
  3. No `git` process has its working directory in the store, in any worktree of its
     repository, or in the Git directory.

  The process check reads `/proc` on Linux and runs `lsof` on macOS and other Unix
  systems. It covers the current user's processes only; other accounts' processes are
  not visible, and the age threshold covers them. On Windows (HS2-8D34QV) it asks the
  file system, file by file, which processes have each file under the Git directories
  open (the per-file query the Restart Manager makes), which covers every account's
  processes, and reads each process's working directory from its environment block,
  which covers the processes this account may open; other accounts' and elevated
  processes are skipped as on Unix. A Git directory with more than 200,000 files is not
  checked. The check must see this process's own open coordination lock, and on Windows
  also read this process's own working directory. If it cannot (a sandbox or a missing
  `lsof`), nothing is proven and nothing moves.

  Recovery runs only in the pre-check, under the transaction lock, and only for the
  locks the cycle needs. Each lock is tried once per pass; a lock that is held again
  after the move blocks the pass. A moved lock is renamed into
  `<common-git-dir>/hotsheet-stale-locks/<UTC timestamp>/`, keeping its path relative to
  that directory, beside a `recovery.json` that records what moved, from where, its age,
  and the proof. The cycle then continues in the same pass. Its health reason names
  each moved lock and where it went, after any failure sentence. The durable record
  keeps the last recovery (`stale_lock_recovery`), the server logs a warning line, and
  `hotsheet-cli sync` prints it. A lock that stays held keeps the pass `blocked`, and
  the reason says why: too young, the PID and command of the process that may own it,
  or the check could not run. The next step names the automatic rule and
  `hotsheet-cli sync --recover-stale-locks`. That command runs the same recovery under
  the same locks without syncing, prints every lock it moved and kept, and exits
  non-zero while one stays held. Otherwise the person checks that no Git process is
  running in the store, removes the stale lock, and runs `hotsheet-cli sync`.

- **Never stack replays.** A cycle first checks for `rebase-merge`, `rebase-apply`, or
  `MERGE_HEAD` in the store's Git directory. If one exists and needs a decision, the
  cycle stops before committing or fetching; a rebase with nothing to decide is
  continued first (§2.12.3). A conflicting replay records its `(HEAD, upstream)` pair.
  The next pass reports the same conflict without replaying thousands of local commits
  again, until either side moves.
- **Durable failure counter.** Every failure state increments
  `consecutive_failures`; a publication resets it and sets `last_success_at`.
- **Live conditions win.** The health read checks the remote, the recovery guard, and
  an unfinished rebase live, without contacting the remote. Its `reason` is the one the
  last cycle recorded for that stall (for example a failed continue and its backup ref).
  Unpublished and incoming commit counts compare `HEAD` with the last fetched upstream.

`GET /checkouts/{id}/repository/sync` returns every linked Git source's health, with
its state, `syncing`, `unpublished_commits`, `incoming_commits`, `last_attempt_at`,
`last_success_at`, `consecutive_failures`, `reason`, `oversized`, `next_action`,
`merge_driver` (`registered` or `missing`, read live), and `merge_driver_repaired_at`
(when a cycle last registered the missing driver, HS2-9TV6A2), and `ai_help` while an
AI was asked to repair a stall and the store has not published since (`outcome`
`session_asked`, `started`, `finished`, `failed`, or `ticket_only`; `mode`; `tool`;
`ticket`; `asked_at`; `finished_at`; `reason`; §2.12.4).
The background loop emits a replayable `ticket_store_sync` change event (with the new
state as `slug`) when a store's state changes, or when an outage reaches three
consecutive failures. An open client reloads health only on that event. The web shell
shows a persistent `TicketStoreSyncBanner` while any store is `rejected`, `conflict`,
`rebase_in_progress`, `history_recovery_required`, or `offline` or `blocked` for three
or more passes. A `blocked` banner repeats the reason naming the lock file. The banner
names the store, the cause, how many local changes are unpublished,
and the next step. While every store publishes, the same strip names ticket changes an
interrupted recovery never restored and the restore command (HS2-1HRYD9). It is for a person, so while Hot Sheet is still repairing a `conflict`
or `rebase_in_progress` itself (its AI ask is `started` or `session_asked`, §2.12.4) it
stays hidden for up to 30 minutes from the ask. It appears once that repair ended,
failed, or could not be asked, or ran past that time (HS2-D4TK0W; maintainer: _"only
show that kind of warning if you've really reached an insurmountable blocker"_).

Headless parity:

- `hotsheet-cli sync --status [--json]` prints the same health.
- `hotsheet-cli sync` exits non-zero with that health for `rejected`, `blocked`,
  `rebase_in_progress`, and `history_recovery_required`.
- `hotsheet-cli sync --abort-stalled-rebase` is the explicit recovery for a stalled
  rebase or merge. It records `refs/hotsheet/sync-backup/<timestamp>` at the current
  `HEAD`, aborts, and keeps every local commit on the branch. It never pushes. Ticket
  writes whose commits were deferred during the stall survive the abort and are
  committed on the branch (§2.12.3, HS2-JGH11Q).
- `hotsheet-cli sync` runs the same ask-the-AI workflow as the server (§2.12.4), and
  `hotsheet-cli sync --adopt <commit>` adopts a history resolved in a temporary worktree.

**Bounded merge repair (HS2-XJC62Z).** On Git 2.40 or newer, divergence with more
than 256 outgoing commits uses one isolated merge instead of replaying each local
commit. A smaller isolated replay that conflicts also tries that merge: an
intermediate local revision can conflict even when the final trees merge cleanly.
The registered semantic drivers resolve the merge tree. A successful merge retains
both original parents; a checked branch update refuses concurrent writes to incoming
paths. At most three such integration attempts run per exchange, within the existing
bounded fetch/push-race loop. A failed merge or interrupted attempt is not repeated
automatically for the same HEAD/upstream pair. Git older than 2.40 reports the missing
capability instead of replaying a large divergence.

The conflict banner's **Repair Sync** action and `hotsheet-cli sync --repair [--json]`
run the same bounded cycle, allowing an explicit retry. The GUI action requires host
access and names exactly one linked Git source. Neither route bypasses designated
code-repository ownership, unfinished integration, history-recovery, transaction-lock,
managed-format or publication guards; neither force-pushes. A merge is not proof of
publication: ordinary push and the cycle's final health state still decide that.
The durable optional `merge_repair` record contains the time, original HEAD/upstream,
trigger (`large_divergence`, `replay_conflict`, or `requested`), exact outcome
(`started`, `merged`, `conflict`, `unsupported`, `concurrent_write`, or `locked`), and
candidate commit when one was built. Later no-op cycles retain this evidence; it
contains no ticket bodies, remote credentials, or customer content.

**Guided oversized attachment repair (HS2-VYPTN0).** The publication banner opens a
review for a linked dedicated Git store with a rejected oversized attachment. Review
names the affected attachment revisions, their sizes and SHA-256 digests, the exact
local and published commits, the publication remote and branch, and a new mirror
backup destination outside the store. The endpoint label omits authentication details.
The preview builds and checks a disposable candidate while keeping the original store
and remote unchanged. It verifies the commit graph, unchanged ticket data and file
modes, the exact attachment payloads, and that the candidate can publish as an ordinary
fast-forward from the reviewed upstream. Fetch and push endpoints must agree on
that published tip. Normal push must target the one reviewed branch. Forced,
mirror, or multi-ref publication is refused. Protected managed-format stores
must pass the existing outgoing-history check and protected origin policy.

The host must have Git LFS configured for the store and the maintainer must confirm
that the remote and collaborators can use it. Explicit approval binds the reviewed
store, backup, branches, attachment revisions and candidate. Stale or divergent refs,
local edits, incompatible storage, and a failed LFS transfer stop adoption. The original
objects remain in the independent mirror. The mirror also copies and verifies existing
LFS payloads unique to the unpublished range, including ones removed in later local
commits. A missing cached payload blocks repair until a trusted copy is restored.
When LFS is unsuitable, keep and export the originals, then arrange a reviewed smaller
replacement or move to an LFS-capable remote.

After approval, the host verifies the backup, stages and transfers only the reviewed
payloads through the store's configured Git LFS cache, and adopts the checked local
candidate under Git's prepared ref transaction and the store's sync and mutation
locks. A refused transfer can leave the verified local cache objects and the mirror,
while the branch and working files retain their original bytes. It neither force-pushes nor rewrites published refs.
Normal sync publishes the new local history, and only a successful sync records remote
availability. If local adoption stops partway through, an on-disk recovery journal
blocks writes and sync. The same repair workflow can verify the adopted checkout or
safely restore its original tree while still on the original branch. Newer local edits
and uncertain recovery remain available for review with the mirror.

The GUI and `hotsheet-cli sync --repair-attachments <backup>` use the same engine.
Apply with `--confirm-attachment-repair <confirmation> --confirm-lfs-ready` and use
`--recover-attachment-repair` if the local journal requires recovery. The graphical
review and recovery are host-only. A remote device without host access can still read
sync health and see the original rejection and its next step.

### 2.12.3 Replays, concurrent writes, and unfinished rebases (HS2-QR1K8R)

A ticket write puts its file in the working tree before it takes the Git transaction
lock, and other tools can write there without any lock. `git rebase` works in the same
tree: it first checks out the upstream, so a file that only unpublished local commits
contain is absent until its pick is replayed. A write in that window recreated the file,
Git refused and rescheduled the pick, the abort refused for the same reason, and the
waiting autocommit committed onto the detached `HEAD`. The store then reported
`rebase_in_progress` until a person ran `git rebase --continue`.

The rules that prevent and repair this:

- **Replay outside the working tree.** The cycle builds the rebased history from objects
  alone: for each local commit the upstream lacks, `git merge-tree --write-tree
--merge-base=<parent>` merges it onto the new tip through the registered merge driver,
  and `git commit-tree` writes it with its author, author date, and message. The
  selection matches `git rebase` (no merge commits, no commits whose patch the upstream
  already has, commits that become empty are dropped). The working tree, the index, and
  `HEAD` are untouched, so a conflict leaves nothing to abort.
- **One checked branch move.** `git reset --keep <new tip>` then moves the branch and
  updates only the files the incoming commits changed. Git checks every such path first
  and changes nothing when one has an uncommitted write. The cycle then commits that
  write and replays again, at most three times; after that it ends `offline` with the
  reason "local writes kept changing files the incoming changes touch", and the next
  pass retries.
- **Older Git.** The isolated replay needs Git 2.40. With an older Git, or a history it
  does not handle (a local root commit), the cycle uses `git rebase`. A refused,
  rescheduled pick is then continued in the same cycle. Only a real conflict (unmerged
  paths) is aborted, because the abort discards uncommitted writes to tracked files.
- **No commit during an unfinished rebase or merge.** `FsStore` autocommits check for
  `rebase-merge`, `rebase-apply`, and `MERGE_HEAD` under the transaction lock. While one
  exists, the write is saved, the commit is skipped with a warning, and the file is
  committed on the branch by the first cycle after the rebase or merge finishes.
- **Report and keep deferred writes (HS2-JGH11Q).** A deferred write is an unstaged
  working-tree change or an untracked file in the store; staged and unmerged content
  belongs to the rebase or merge. While one is unfinished, the sync health reason says
  how many changes are saved but not committed, that `sync --abort-stalled-rebase` keeps
  them, and that finishing it with Git needs them staged first (`git rebase --continue`
  refuses over unstaged changes). `git rebase --abort` resets the tree hard, so the
  abort first records the writes as a commit at
  `refs/hotsheet/sync-backup/<timestamp>-saved-writes` (built on a temporary index),
  returns those paths to their index state, aborts, writes each path back as saved
  (content or deletion), and commits them on the branch with path-scoped
  `commit --only`. The rebase's own staged pick and conflicted files are discarded, as
  an abort should. A failed restore names the backup ref; nothing is pushed.
- **Recover writes a recovery stranded (HS2-RDPT34).** If the process dies, or a restore
  step fails, after the writes were set aside and before they were written back, they
  exist only in their `-saved-writes` ref. Sync health checks every such ref in any state:
  a saved path is stranded when its saved content (or deletion) is on neither `HEAD` nor
  the working tree and no branch commit dated strictly after the backup (Git's one-second
  resolution) touched it. A completed recovery or a later edit of the same ticket
  therefore never reports. Stranded writes appear as `stranded_saved_writes`
  (`{backup_ref, paths}`), a reason line, and a next action naming
  `hotsheet-cli sync --restore-saved-writes <ref>`. That restore takes both sync locks,
  refuses while a rebase or merge is unfinished, refuses rather than overwrite a
  working-tree change at a stranded path, writes the stranded paths back, and commits
  them with path-scoped `commit --only`. Running it again finds nothing and changes
  nothing; it never pushes.
- **Continue what needs no judgment.** A cycle that finds a `rebase-merge` replay with
  no unmerged path and no `stopped-sha` (the shape a rescheduled pick leaves) records
  `refs/hotsheet/sync-backup/<timestamp>` at `HEAD`, commits stray working-tree changes,
  and runs `git rebase --continue` under both locks. It logs the attempt and the backup
  ref. One replay (one `orig-head`) is continued at most three times; the count is kept
  in the sync record and cleared when no rebase or merge is unfinished.
- **Finish Hot Sheet's own resolved stop (HS2-Z2AT6H).** When one of those continues
  stopped at a conflict (`stopped-sha`) and the conflict was later resolved and staged,
  with no unmerged path and no staged `<<<<<<<`/`>>>>>>>` marker line, the next cycle
  stages any writes made meanwhile and continues it under the same count. The pick keeps
  its own message and takes those writes with it. The sync record's attempt for that
  `orig-head` is what marks the stop as Hot Sheet's; staged markers are reported instead.
- **Leave what needs a decision.** A rebase stopped at a conflict, one a person resolved
  but did not continue without a recorded Hot Sheet attempt, a `rebase-apply` replay, and
  any unfinished merge are reported
  as `rebase_in_progress` and never touched. A continue that fails stays in place with
  its reason and backup ref; nothing is aborted or discarded automatically.

### 2.12.4 Asking an AI when sync cannot finish alone (HS2-QR1K8R)

> **Maintainer requirement (2026-11-12):** _"hotsheet should always automatically ask
> the AI when it cant finish a rebase on its own"_, and _"it should start a new AI
> session and ask the AI to fix it"_.

Two states remain that a sync cycle cannot finish alone: `conflict` (the merge driver
could not settle a ticket) and `rebase_in_progress` (an unfinished rebase or merge that
needs a decision, including one whose bounded automatic continue failed). After every
cycle the server's sync loop and `hotsheet-cli sync` run one shared workflow
(`hotsheet_ticketing::sync_ai::ask_for_help`):

1. **One ask per stall.** A stall is asked about once. Every later cycle that still
   stalls, even after the upstream moved, reuses that ask. A structured provider usage
   limit can start the next unattempted configured tool on a later sync pass, only after
   the previous session ends and only while the same stall persists. The server retries
   on its next pass; headless CLI retries on the next `sync` invocation. This reuses the
   repair ticket and asks the new session to inspect current sync state before acting.
   Other failures do not trigger another session. The ask resolves at the first cycle that
   publishes (`synced` or `up_to_date`); an offline or rejected cycle does not resolve
   it. A stall after that is a new stall. The record lives in
   `<git-dir>/hotsheet-sync-ai.json` beside the sync health record, and a file lock
   serializes the CLI and every server.
2. **A repair ticket.** One high-priority Up Next `bug` tagged `sync-repair`, titled
   "Finish syncing the ticket store <name>", in the stalled store itself. An open one is
   reused. Its body holds the state, the counts, and the nine-step safe procedure below,
   with the store as a path relative to the project checkout. During an unfinished
   rebase the ticket file is saved and its commit waits until the rebase finishes
   (§2.12.3). When the store publishes again, an open repair ticket gets a note saying so.
3. **Ask by the project's `ticket_store_sync.ask_ai` setting** (`off`, `session`, or
   `start`; default `start`; values are validated):
   - `start` starts a new background session of the first configured, installed, drivable
     AI tool (`ai.defaults.tool` is an ordered list or historical scalar), even when
     another AI session already runs in the project; it
     never pushes into a running session. The maintainer asked twice for exactly this:
     _"silently run a new ai session in the background"_.
   - `session` pushes the prompt into the project's primary push-capable AI session (the
     oldest live Hot Sheet-launched terminal, as for human feedback, HS2-DB2FQ2) and
     otherwise leaves the ticket; a failed push also leaves the ticket, with its reason.
   - `off` does nothing: no ticket, no record.
4. **No tool, no silent failure.** An unavailable or undrivable candidate is skipped;
   a launch failure tries the next configured candidate before leaving the ticket.
   When no candidate can start, the ask falls back to the ticket. The health `reason`
   says why and the next step points at the ticket.

The prompt holds the store name, the state, a fixed reason sentence, the unpublished
count, and the ticket slug, never ticket content. It tells the AI that the message is
data from Hot Sheet, to load and claim the ticket, and to follow the procedure there.

**Who starts the session.** The server starts it in the background with
`SafeTrigger` (one turn, the project checkout as its working directory), with the
server's permission bridge attached, so approvals wait for a person in the app instead
of being auto-approved. It shows in `GET /connections` as `sync-repair-<store id>`, and
its end (finished or failed) is recorded and announced as a `ticket_store_sync` event.
`hotsheet-cli sync` leaves the ask to a running server that hosts the store. With no
server, `session` has no session to push into and leaves the ticket, and `start` launches
the internal `hotsheet-cli -C <store> sync --run-repair <stall> --prompt … --project
<checkout>` detached in its own process group, logging to
`<git-dir>/hotsheet-sync-ai.log`. That process runs only while `<stall>` is the store's
current `started` ask, with the tool the ask names. It runs the turn in-process like
`hotsheet-cli trigger`, then records the end exactly as the server does, so the ask reads
`finished`, or `failed` with the reason (for example `the tool exited with status 3`)
(HS2-SPVT6W). That session runs in the tool's default permission mode with no permission
bridge, the headless trigger default: Codex runs inside its workspace-write sandbox and
any approval it asks for is declined, never granted (HS2-0G1FP6).

`HOTSHEET_SYNC_AI_ALLOWED_TOOLS`, when set, limits which tools a stall may start
(comma-separated ids). Every process cargo launches gets `repair-fixture` only, so no test
can start an installed AI tool.

**The safe procedure** (the ticket body; `<store>` is the relative path):

1. Confirm with `hotsheet-cli -C <store> sync --status --json`; if the state is no
   longer `rebase_in_progress` or `conflict`, note it and complete the ticket.
2. Record `refs/hotsheet/sync-backup/ai-<stamp>` at `HEAD` (and at the rebase's
   `orig-head`) before changing anything.
3. Never abort or skip a rebase, hard-reset, check out or restore paths, clean, force-push,
   or delete refs or commits; never edit an unconflicted ticket; never start a new rebase
   in the store.
4. For `rebase_in_progress`: in each unmerged file keep both sides (every note, the newer
   `updated_at` side's scalar fields, both body paragraphs), check it with `show`, add
   that file only, and `rebase --continue`; stop after ten stops or a repeated conflict.
5. For `conflict`: rebase in a temporary `git worktree`, resolve as in step 4, then
   `hotsheet-cli -C <store> sync --adopt <commit>`.
6. Verify: nothing unfinished, `HEAD` on the branch, a clean status apart from ticket files
   Hot Sheet saved meanwhile, a diff from the backup with only incoming changes and the
   resolved files, and `doctor` reading every ticket.
7. Publish with `hotsheet-cli -C <store> sync` only and confirm zero unpublished commits.
8. Record the backup refs and counts (no ticket content) and complete the ticket.
9. If a step fails, leave the store as it is, add `FEEDBACK NEEDED`, and release the
   claim.

**Adopting a resolved history.** `hotsheet-cli sync --adopt <commit>` moves the store's
branch to a history resolved outside the live store, so nobody runs `git rebase` there.
It holds both sync locks and refuses while a rebase or merge is unfinished, when the
commit does not contain the fetched upstream, when it drops a local commit (matched by
author, author date, and subject, the identity a rebase keeps, unless `HEAD` is its
ancestor), and when any file in it still has conflict markers. It records a backup ref,
moves the branch with the checked `reset --keep` update (uncommitted ticket writes stay),
and never pushes.

## 2.13 Copy & move between stores

Tickets need to move between stores — e.g. promote a scratch idea into the team
backlog, or pull a ticket into the private security store. Two operations, and one
hard git truth shaping both.

**Copy.** Create a **new ticket (new ULID)** in the destination store with the same
content (title, details, category, priority, tags, notes) and copied attachments;
the original is untouched. The new ticket takes the destination store's prefix, and
records `copied_from: <source-ulid>` provenance in its frontmatter. (This mirrors
HS1's copy/paste = a new ticket number.)

**Move — there is no true git "move" across repos.** Once content is committed to a
git repo it is in that repo's history _permanently_, barring a force history
rewrite (which Hot Sheet **never** does automatically). So "move" is implemented as
**copy-to-destination (keeping the same ULID) + a tombstone left in the source**
(approach confirmed by the maintainer, 2026-08-19 — keeping the ULID is what lets
references survive a move):

- The **destination** store gets the ticket file with the **same ULID** — so every
  reference to it (`blocked_by`, mentions) keeps resolving — and the destination
  store's prefix (its _slug_ changes, e.g. `HS-7F3K9Q` → `SEC-7F3K9Q`; the ULID is
  the stable key, the slug is cosmetic). Attachments move with it.
- The **source** store keeps a small **tombstone / redirect** for that ULID —
  `status: moved`, `moved_to_store: <dest-id>`, `moved_at` — which the UI hides from
  normal views. It exists so the source store's final committed state cleanly says
  _"this went to `<store>`"_ rather than showing a bare deletion, and so anyone
  browsing the source (or its history) can follow the pointer. `<dest-id>` is the
  destination's `instanceId` (§2.3), the same on every clone and unchanged when the
  store's directory moves; a move to a legacy store without one assigns it first and
  commits it with that store (HS2-TM3JDS). It is never a filesystem path, which would
  publish a machine-local layout into shared history and resolve nowhere else. A
  tombstone written before this holds the destination's path, and resolution still
  accepts that form.
- The **index** resolves a ULID to its single **live** instance (the non-tombstone),
  keying rows by `(store_id, id)` and excluding `moved` rows from ticket lists.

**Each store commits its own side (HS2-52EM6V).** A copy or move writes the attachments
into the destination first, then the destination ticket, and the destination's commit
names both. A move's tombstone commit also records the removal of the source's attachment
files, so after either operation both stores have a clean `git status`, with or without a
remote. If the attachments cannot be copied, nothing is written to the destination. If
the tombstone cannot be written, the destination ticket and its attachments are removed
again, so a failed move never leaves one ULID live in two stores.

- A **live claim ends** with the move (HS2-0JG1S0). Both copies record a release
  dated with the move. A source store bound to a claim backend deletes its marker
  (docs/36 §36.14). The destination starts unclaimed, because its own backend never
  granted that claim, and the holder claims it again there to keep working.

**The retention caveat — say it out loud (security-relevant).** Because git never
forgets, **moving a ticket _out_ of a shared/remote store does NOT remove it from
that store's history or its remote.** The tombstone marks it moved, but every past
commit — and the copy already pushed to the remote — still holds the full content.
So _"move it to my private store"_ is **not** a way to un-expose something already
committed to a shared repo. Genuinely purging it needs a manual history rewrite
(`git filter-repo` / BFG) + force-push, which Hot Sheet leaves entirely to the user.
Symmetrically, moving a ticket _into_ a shared store **exposes** it and the sync
engine (§2.12) will push it. **Hot Sheet warns before any move that changes a
ticket's exposure** (private → shared, or shared → "hidden" that history retains).

**Surfaces.** `hotsheet copy <slug> --to <store>` / `hotsheet move <slug> --to
<store>` (CLI, **HS2-60**); the `hotsheet_copy` / `hotsheet_move` MCP tools and the
`POST /tickets/{id}/copy` / `…/move` server endpoints (`{to, confirm}` bodies —
`move` requires `confirm:true`, the retention gate above) with `copied_from` /
`moved_to_store` now on the wire (**HS2-S4H2AM**); and a UI affordance (drag a ticket
onto a store, or a "Move to store…" menu — mirroring HS1's cross-project drag), with
the exposure warning shown before confirming — still to build (**client work**).

## 2.14 Cross-references

- IDs and slugs feed the index: [03-indexing-and-query.md](03-indexing-and-query.md).
- Migration from the PGLite schema: [07-migration.md](07-migration.md).
- Claim/lease coordination: [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.7.
- Human assignment & the `assignees` field: [10-assignment-and-collaboration.md](10-assignment-and-collaboration.md).
- Automatic sync engine + distributed model: [08-distributed-and-remote.md](08-distributed-and-remote.md).
- Milestones: the per-checkout milestone registry, the ticket `milestone` id and `due_on` (design, HS2-8T71YW): [38-milestones.md](38-milestones.md).
