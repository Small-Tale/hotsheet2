# 17. Ticket File Format — canonical field schema

> **Status: Decided (the reference the parser is built against).** This consolidates
> the ticket-file schema previously scattered across [02](02-ticket-storage.md)
> (§2.5/§2.6a/§2.11/§2.13) and [10](10-assignment-and-collaboration.md) into
> **one source of truth** for the default git provider's
> `hotsheet-model`. When a field's semantics need prose, this links back to the
> owning doc; the _field list + types + tiering_ live here.

A ticket is one Markdown file (`<ulid>.md`) = **YAML frontmatter** (structured
fields) + a **Markdown body** (`details`) + an optional `## Notes` section. See
[02](02-ticket-storage.md) §2.5 for the narrative.

## 17.1 Data tiers (where each field lives)

- **Shared** — committed in the ticket file; synced to the team. (Most fields.)
- **Local** — per-user/per-machine, **never committed**; lives in a gitignored
  overlay ([02](02-ticket-storage.md) §2.11 Tier B), keyed by ticket ULID.
- **Derived** — not stored in the file at all; computed into the index
  ([03](03-indexing-and-query.md)) and rebuildable. Listed for completeness.

## 17.2 Frontmatter fields

| Field                                                                                    | Type                                                                                                                                         | Req?           | Tier   | Notes                                                                                                                                                                                                                                                                                                                                         |
| ---------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- | -------------- | ------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`                                                                                     | ULID (26-char)                                                                                                                               | yes            | shared | The real key. [02](02-ticket-storage.md) §2.4                                                                                                                                                                                                                                                                                                 |
| `slug`                                                                                   | string, **ALL-CAPS** (`HS-7F3K9Q`)                                                                                                           | yes            | shared | Derived from `id` + store prefix; display handle                                                                                                                                                                                                                                                                                              |
| `title`                                                                                  | string                                                                                                                                       | yes            | shared |                                                                                                                                                                                                                                                                                                                                               |
| `details`                                                                                | (the Markdown **body**, not frontmatter)                                                                                                     | no             | shared | Long description                                                                                                                                                                                                                                                                                                                              |
| `category`                                                                               | string (enum id)                                                                                                                             | yes            | shared | Configurable categories                                                                                                                                                                                                                                                                                                                       |
| `priority`                                                                               | `highest\|high\|default\|low\|lowest`                                                                                                        | yes            | shared |                                                                                                                                                                                                                                                                                                                                               |
| `status`                                                                                 | `not_started\|started\|completed\|verified\|backlog\|archive\|deleted\|moved`                                                                | yes            | shared | Set unchanged from HS1 + `moved` tombstone. HS2-24                                                                                                                                                                                                                                                                                            |
| `started_phase`                                                                          | `analyzing\|planning\|working\|initial_testing\|integrating\|final_testing` \| null                                                          | no             | shared | Optional progress within `started`; absent on legacy tickets and cleared on exit from Started. `final_testing` without a claim keeps remote CI work visible while claim-next skips it.                                                                                                                                                        |
| `up_next`                                                                                | bool                                                                                                                                         | no (def false) | shared |                                                                                                                                                                                                                                                                                                                                               |
| `tags`                                                                                   | list<string> (normalized lowercase)                                                                                                          | no (def `[]`)  | shared |                                                                                                                                                                                                                                                                                                                                               |
| `blocked_by`                                                                             | list<ULID>                                                                                                                                   | no (def `[]`)  | shared | Flat dependency gate; cycle-checked                                                                                                                                                                                                                                                                                                           |
| `follow_ups`                                                                             | list<{project_id, connection_id, native_id}>                                                                                                 | no (def `[]`)  | shared | Explicit source-to-follow-up links; qualified across project sources (HS2-2Z11A5)                                                                                                                                                                                                                                                             |
| `orchestration_links`                                                                    | list<{target_id, connection_id, native_id?, relation, operation_id?}>                                                                        | no (def `[]`)  | shared | Links from an orchestration ticket to tickets in declared targets (HS2-AZ15GA, [26](26-orchestration-projects.md) §26.3); `relation` is `planned`, `observed`, `created` or `validated`; never a slug, origin or path                                                                                                                         |
| `blocked_reason`                                                                         | string                                                                                                                                       | no             | shared | Free-text "waiting on"                                                                                                                                                                                                                                                                                                                        |
| `group`                                                                                  | string                                                                                                                                       | no             | shared | The one ticket group this ticket belongs to (HS2-PDSHNN): a group id from the project's registry (HS2-9KZSD4), or a legacy name; absent = ungrouped; see §17.4                                                                                                                                                                                |
| `milestone`                                                                              | string (milestone id)                                                                                                                        | no             | shared | The one milestone this ticket belongs to (HS2-A820C1): a registry id from the project's milestone registry; absent = none; see §17.4                                                                                                                                                                                                          |
| `due_on`                                                                                 | string (`YYYY-MM-DD`)                                                                                                                        | no             | shared | The ticket's own due date (HS2-A820C1); its effective due also reads its open milestone's date; see §17.4                                                                                                                                                                                                                                     |
| `created_at`                                                                             | RFC3339                                                                                                                                      | yes            | shared |                                                                                                                                                                                                                                                                                                                                               |
| `created_by`                                                                             | { role:`human\|ai\|system`, id:string?, on_behalf_of:`human`? } \| null                                                                      | no             | shared | Who created the ticket (HS2-9FPHWY), from the creating call's actor; write-once. Absent on older tickets and for unspecified callers, which mean unknown, never human or AI. `on_behalf_of: human` (HS2-BZQ5V6) marks an AI creator acting for a person (role stays `ai`); older readers ignore the key and drop it if they rewrite the file. |
| `updated_at`                                                                             | RFC3339                                                                                                                                      | yes            | shared | Drives last-writer-wins merges (§2.7)                                                                                                                                                                                                                                                                                                         |
| `completed_at`                                                                           | RFC3339 \| null                                                                                                                              | no             | shared |                                                                                                                                                                                                                                                                                                                                               |
| `verified_at`                                                                            | RFC3339 \| null                                                                                                                              | no             | shared |                                                                                                                                                                                                                                                                                                                                               |
| **Close outcome** ([02](02-ticket-storage.md) §2.6a)                                     |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `closed_at`                                                                              | RFC3339 \| null                                                                                                                              | no             | shared |                                                                                                                                                                                                                                                                                                                                               |
| `close_reason`                                                                           | `completed\|not_planned\|duplicate\|obsolete\|works_as_designed` \| null                                                                     | no             | shared | **Optional**, orthogonal to `status`. HS2-24/61                                                                                                                                                                                                                                                                                               |
| `duplicate_of`                                                                           | ticket reference \| null                                                                                                                     | cond.          | shared | Required iff `close_reason == duplicate`; legacy bare ULID or exact `@project/connection:native-id`                                                                                                                                                                                                                                           |
| **Coordination** ([05](05-ai-tool-plugins.md) §5.7)                                      |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `claimed_by`                                                                             | string (worker id) \| null                                                                                                                   | no             | shared | Ephemeral; lease-expiring                                                                                                                                                                                                                                                                                                                     |
| `claim_lease_expires_at`                                                                 | RFC3339 \| null                                                                                                                              | no             | shared |                                                                                                                                                                                                                                                                                                                                               |
| `claim_eta_at`                                                                           | RFC3339 \| null                                                                                                                              | no             | shared | The live claim holder's estimated completion time (HS2-DQQ0AX); set by `claim`/`renew --eta`, cleared with the claim.                                                                                                                                                                                                                         |
| `worker_label`                                                                           | string \| null                                                                                                                               | no             | shared | Human worker name                                                                                                                                                                                                                                                                                                                             |
| `claim_host`                                                                             | string (opaque host id) \| null                                                                                                              | no             | shared | The Hot Sheet host (machine home `host-id`) whose worker holds the live claim (HS2-DQJPW0); set by claim and renew, cleared with the claim. Readers compare it with their own host to mark remote claims; absent means unknown.                                                                                                               |
| `claim_count`                                                                            | int (def 0)                                                                                                                                  | no             | shared | Poison-retry counter                                                                                                                                                                                                                                                                                                                          |
| `claim_history`                                                                          | list<{ id:ULID, kind:`claim\|renew\|release`, worker:string, at:RFC3339, lease_expires_at:RFC3339?, eta_at:RFC3339?, worker_label:string? }> | no (def `[]`)  | shared | Append-only lifecycle. Claim/renew expiry is the exact implicit end when no release event follows.                                                                                                                                                                                                                                            |
| **Assignment** ([10](10-assignment-and-collaboration.md) §10.2)                          |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `assignees`                                                                              | list<email>                                                                                                                                  | no (def `[]`)  | shared | git identities; roster maps to names                                                                                                                                                                                                                                                                                                          |
| `review_requests`                                                                        | list<{ who:email, kind:`work\|feedback\|review\|fyi`, by:ULID, at:RFC3339, requested_by:email? }>                                            | no (def `[]`)  | shared | Merge by set-union on `by`; a removal on one side stays removed (HS2-3154K8); new writes identify the requester                                                                                                                                                                                                                               |
| **Superseded mirror provenance** ([16](16-external-sync-interface.md) §16.9)             |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `external`                                                                               | list<{ system:`github\|gitlab\|jira`, repo:string, id:string, url:string, synced_at:RFC3339, remote_hash:string }>                           | no             | shared | Accepted for compatibility/migration provenance; new direct-provider tickets do not use git files and new git tickets do not need this field                                                                                                                                                                                                  |
| **Move tombstone** ([02](02-ticket-storage.md) §2.13) — only on a `status: moved` record |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `moved_to_store`                                                                         | store-id string                                                                                                                              | cond.          | shared | Redirect target: the destination store's `instanceId` (legacy tombstones: its path, HS2-TM3JDS)                                                                                                                                                                                                                                               |
| `moved_at`                                                                               | RFC3339                                                                                                                                      | no             | shared | Timestamp recorded on the source tombstone for a cross-store move. Older tombstones may omit it (HS2-7F8DGD).                                                                                                                                                                                                                                 |
| **Provenance**                                                                           |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `copied_from`                                                                            | ULID                                                                                                                                         | no             | shared | Set by a cross-store copy (§2.13)                                                                                                                                                                                                                                                                                                             |
| `transfer_operation_id`                                                                  | string                                                                                                                                       | no             | shared | Stable idempotency key for an explicit provider transfer ([16](16-external-sync-interface.md) §16.7)                                                                                                                                                                                                                                          |
| `transferred_from`                                                                       | qualified ticket ref                                                                                                                         | no             | shared | Source connection + native id (`connection:native-id`) for that transfer                                                                                                                                                                                                                                                                      |
| `legacy_number`                                                                          | string (e.g. `HS-1234`)                                                                                                                      | no             | shared | The HS1 ticket number this ticket was imported from, retained so legacy references resolve/search against the new ticket (HS2-4H2ZR1). Provenance metadata, not an HS2 identity; only the importer sets it                                                                                                                                    |
| **Schema**                                                                               |                                                                                                                                              |                |        |                                                                                                                                                                                                                                                                                                                                               |
| `schema`                                                                                 | guarded string (`hotsheet/v2-bounded-notes` through `hotsheet/v6-annotation-arrow-heads`)                                                    | yes            | shared | On-disk writer/version guard; normalized to model/API schema integer 2–6 after parse. Legacy numeric `1` remains read-compatible.                                                                                                                                                                                                             |

**Not in the file (Local / Derived):**

- The HS1 ticket number is retained in the shared `legacy_number` frontmatter field
  (above), so old `HS-N` references resolve and search against the new ticket
  (HS2-4H2ZR1). It is provenance metadata, not an HS2 identity.

| Field                                                   | Tier        | Where                                                                              |
| ------------------------------------------------------- | ----------- | ---------------------------------------------------------------------------------- |
| `last_read_at` / unread                                 | **local**   | gitignored overlay (per-user read tracking)                                        |
| feedback **drafts**                                     | **local**   | overlay; a `feedback_draft` note becomes a shared `regular` note on submit (§17.3) |
| UI/view state                                           | **local**   | overlay / machine settings                                                         |
| `store_id`                                              | **derived** | the store the file physically lives in (positional, §2.2.1); index only            |
| computed slug-collision suffix, FTS content, tag facets | **derived** | index only                                                                         |

## 17.3 Notes (the `## Notes` section)

Canonical files explicitly bound the Markdown body, the Notes container, and every
note. This makes headings inside notes unambiguous and leaves a safe boundary for
future top-level sections:

```markdown
<!-- hotsheet:body:begin -->

Ticket details can contain arbitrary Markdown, including a `## Notes` heading.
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

The reader remains backward-compatible with schema-1 files that use `## Notes`
followed by one-sided `<!-- note: … -->` markers through EOF. Explicit store-format
activation upgrades every healthy ticket in that store to bounded blocks and the guarded
`schema: hotsheet/v2-bounded-notes` marker before advancing the store metadata to
the guarded `schemaVersion: "hotsheet/v2-guarded-tickets"` marker. Those strings are
intentionally incompatible with the old numeric deserializers: the store marker blocks
stale creates, while the per-ticket marker blocks stale edits during the transitional
migration. A stale pre-bounded-notes CLI/MCP/server therefore fails before it can create
legacy data or rewrite and drop history. Current writers likewise refuse store/schema
guards newer than they understand. Unsupported ticket guards carry the stable
`upgrade_required` classification and explicit update guidance rather than being
presented as corruption. See [19](19-format-compatibility.md).
A line of user-authored Markdown that looks
like a reserved `<!-- hotsheet:… -->` marker is backslash-escaped on disk and restored
on read. Content after `hotsheet:notes:end` is rejected by current readers rather
than swallowed or discarded; a future schema can define such a section explicitly.

| Note field         | Type                                                         | Notes                                                                                                                                                                                                                  |
| ------------------ | ------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`               | ULID                                                         | stable identity and chronological tie-breaker (§2.6/§2.7)                                                                                                                                                              |
| `kind`             | `regular\|activity\|feedback_needed\|feedback_draft\|status` | default `regular`. **`feedback_draft` is LOCAL** (overlay), the others shared. §2.6                                                                                                                                    |
| `kind_explicit`    | optional `true`                                              | An author intentionally selected this kind; suppresses legacy prose inference on Regular (HS2-CV5NMC). Absent/false retains legacy behavior.                                                                           |
| `created_at`       | RFC3339                                                      | immutable creation time; primary timeline order                                                                                                                                                                        |
| `edited_at`        | RFC3339                                                      | last text, confidence, kind, or response-link edit; equals `created_at` when never edited                                                                                                                              |
| `summary`          | optional plain text                                          | concise Timeline headline, encoded as UTF-8 hex in the forward-compatible `summary_hex:` note-marker token; primarily supplied for `activity`/`status` notes                                                           |
| `confidence`       | optional integer 0-100                                       | AI completion confidence (HS2-DWTJ43) as the plain `confidence: NN` note-marker token after `summary_hex:`; out-of-range or malformed values parse as absent                                                           |
| `actor`            | optional `human\|ai\|system` plus id                         | who wrote the note (HS2-32QDZ3): `actor: ai` plus an optional `actor_id_hex:` (UTF-8 hex id); an unknown role parses as absent                                                                                         |
| `feedback_request` | optional `true`                                              | New `feedback_needed` notes carry `feedback_request: true` and remain open until their own linked response arrives (HS2-W1ENZD). Absent on legacy notes.                                                               |
| `response_to`      | optional note ULID                                           | A regular answer or `No response needed` acknowledgement names the request it closes. An edit may add, change, or remove it on an existing earlier-request reply (HS2-J4G9GB). Distinct from AI thumbs `feedback_for`. |
| text               | Markdown                                                     | rendered; raw HTML escaped                                                                                                                                                                                             |

Explicit `kind_explicit: true` is optional additive metadata. Current readers honor
an explicit Regular classification even when its body contains the legacy request
marker; omitted kinds retain legacy inference. Kind corrections update this marker
and `feedback_request` together and append an activity audit containing only the
note id and previous/next kinds, preserving original authorship, text, creation time,
responses and evidence. Replaying the same correction adds no duplicate audit.
`feedback_draft` cannot replace a persisted kind because it is local-only.
Because such a note opens no request, writers return a non-fatal warning when an
append or edit leaves an explicit Regular note (other than a `response_to` reply) with
an unquoted marker; the file is written unchanged (HS2-C1CFSH).
AI-authored notes get two more non-fatal warnings (HS2-4ZC8VT); the kind is never inferred
from them, so the HS2-RG6Z9H line-start rule stays the only inference. A note whose kind
resolves to Regular (explicit or omitted, not a `response_to` reply) warns when it asks the
maintainer a question: a choice group that names an uppercase `CHOICE`, or a `FEEDBACK
NEEDED` label inside a heading, in emphasis or before a colon. Quotes and code never count,
and a plain prose mention stays silent. The repair is to set `feedback_needed` on that
note id. A feedback request that cites a ULID-shaped internal id, such as a note id, warns
that it must restate each question and its options. Human and unattributed notes do not
get these warnings.
A details-body marker counts as a request only while no note participates in a
feedback exchange (any Regular or `feedback_needed` note other than AI thumbs
feedback); typed requests and their replies therefore take precedence (HS2-NVD36W).
Details use a stricter marker than notes (HS2-FF9ZMS): a details line opens a request
only when it _begins_ with the case-sensitive phrase. The line may have up to three
spaces of indentation and an optional Markdown heading, list or emphasis prefix. The
phrase must be followed by the end of the line or a non-word character. Quoted lines,
fenced code, indented code, inline code and mid-line mentions never count, so prose
that describes feedback state cannot flag a new ticket.
Notes whose kind was omitted use the same line-start rule (HS2-RG6Z9H), on append and
when a stored Regular note without `kind_explicit` is read. AI notes routinely discuss
the marker, so a mid-line mention no longer turns a note into a request. Notes alone
also accept HS1's urgent form, `IMMEDIATE` and one space before the phrase, because
HS1's ask-feedback tool wrote it at the start of a note. A stored `kind: feedback_needed`
is never re-inferred: a request written earlier from a mid-line mention stays a request
until its kind is corrected. The HS2-C1CFSH warning follows the same rule, so an
explicit Regular note that only mentions the marker mid-line is not warned about.
`crates/hotsheet-model/src/details_feedback_marker_cases.json` is the shared case table
for details and notes in the core and the web client; its `notes_also_open` cases differ.
HS1 read the phrase anywhere on an unquoted line. `hotsheet-cli import` applies that
rule once (`Note::hs1_text_requests_feedback`) and writes a matching HS1 note as
`kind: feedback_needed`, so imported notes keep their HS1 meaning. Stores imported
before HS2-RG6Z9H hold such notes as Regular without a kind; their HS1 tool prompts
begin with the marker and still count, while a mid-line-only mention now reads as
Regular.
Older readers ignore this marker and may still infer feedback; older writers may
strip it. Upgrade every writer before relying on explicit intent. This additive
marker does not claim compatibility with old inference semantics (HS2-CV5NMC).
External providers carry explicit kind in their existing Hot Sheet comment metadata
as `<!-- hotsheet-note-kind:regular -->` (or another valid shared kind), after a
valid note-id marker. Unmarked or malformed metadata retains legacy inference.

AI thumbs feedback for a source note carries an optional `feedback_for: <ulid>` token
in the note marker. Writers derive it from the known `AI feedback for note:<ulid>:`
first line; readers still recognize that prefix in older files without the token.
The marker keeps the association if the feedback text is edited. Other note kinds and
feedback for non-note targets omit it. Older bounded-note readers ignore this token.
Unmarked older feedback notes retain the sequential latest-request/latest-regular-note
interpretation. New feedback requests and replies use `feedback_request` and
`response_to` in the note marker so unrelated notes cannot close a request.

New AI thumbs notes also carry `ai_feedback_hex: <UTF-8 JSON in hex>`. The JSON has
`target` (`note:<id>`, `activity:<id>`, or `conversation:<id>`), `rating`
(`helpful`, `not_helpful`, or `null` after withdrawal), and optional `explanation`.
The enclosing note supplies the stable feedback ID, `actor` rater, immutable
`created_at`, and last revision `edited_at`. Correcting or withdrawing a rating
edits that same note; its readable text shows the current state. Older readers
ignore the marker, and current readers derive a rating from the exact legacy
first-line phrases only when the structured marker is absent. A structured
withdrawal overrides any old phrase still in the note text.
Git-to-Git ticket copy preserves this metadata and remaps note/activity targets
to the copied source note ID. A destination without structured feedback capability
rejects such a copy before creating a partial ticket.

An AI-authored note gains `human_edited: true` in its marker when an explicit human
actor persists different text or changes its kind or confidence (HS2-5E8Y9R). The original `actor:` stays unchanged. Unchanged saves,
AI edits, and edits to other metadata do not set the token. Once set, it records that a
human edited the note even if a later edit restores the original text. Older notes
without the token are treated as not marked.

A scored marker looks like
`<!-- hotsheet:note:begin <ulid> created_at: … edited_at: … summary_hex: … confidence: 82 -->`.
Older bounded-note parsers ignore the unknown token, so writing it needs no schema
guard bump. The same holds for the authorship tokens, for example
`… confidence: 82 actor: ai actor_id_hex: 636c61756465 -->`. Writers only emit validated integers; the ticket's current confidence is a
read-time derivation (`docs/02` §2.6), never a frontmatter field.

The hex marker encoding keeps summaries single-token and comment-safe while remaining
ignorable by older bounded-note parsers. Missing summaries are valid: clients derive a
bounded first-line fallback for legacy files and external providers. The full note text
is authoritative and always appears in Notes; no client performs AI summarization while
reading or rendering a ticket.

Legacy note blocks with a leading `timestamp — text` map that timestamp to both
fields. Timestamp-less legacy blocks deterministically derive both values from their
ULID; migration never consults filesystem modification time.

## 17.3a Attachments

Shared frontmatter contains an `attachments` sequence. Each item has a stable ULID
`id`, display/storage `filename`, and immutable RFC3339 `created_at`. Its payload is
`attachments/<ticket-id>/<attachment-id>/<filename>`. Renames change only `filename`;
copy/move/sync/Git preserve all three metadata values. For legacy direct-child payloads,
the store deterministically derives the id from ticket id + filename and uses the
ticket's own `created_at`; filesystem modification time is never authoritative.
Local attachment writes and renames keep filenames unique within one ticket using a
case-insensitive comparison. A collision preserves the requested stem and extension and
adds the first available numeric suffix (`proof.png`, `proof (2).png`, …), including
when several files with the same name arrive in one atomic evidence batch. This keeps
human-authored `attachment:filename` references unambiguous while the ULID remains the
durable storage identity. Bare attachment ULIDs are not note-reference syntax: Git-backed
note writes conservatively replace an unambiguous prose occurrence with the same-ticket or
cross-ticket filename reference. Code spans/blocks, URL and path segments, and ambiguous or
ambiguous ids stay byte-for-byte literal so documentation of storage identities is not rewritten.
Filenames containing backticks use a CommonMark code-span delimiter longer than any backtick run
in the filename, so every valid attachment filename has a canonical note reference.

An attachment `filename` must be exactly one path component (HS2-SY15VS): non-empty, at
most 255 bytes, not `.` or `..`, and free of `/`, `\`, NUL, absolute paths and drive
prefixes. Ticket files arrive by Git sync from other clones, so the parser refuses a ticket
whose attachment names anything else, and the store asserts the same rule again before
every payload read, removal, rename and host open/reveal. The whole ticket is refused
rather than the entry dropped: a later rewrite can then never silently lose that
attachment, the file stays byte-for-byte on disk, and the ticket appears in the
corrupt-ticket listing with the attachment id and reason for repair. Writers reduce a
requested name to the text after its last `/` or `\` and fall back to `attachment` when
nothing safe remains, so they never store a name the parser refuses; legacy payload
discovery skips any directory entry the rule rejects.

Older Unix uploads could store a name such as `shots\a.png`, because the earlier basename
helper kept backslashes. `hotsheet-cli doctor --repair-attachment-names` (HS2-Z8X4XP) makes
such tickets readable again, and the corrupt-ticket listing names this command. It changes
only tickets whose sole parse failure is an unsafe attachment name. Each unsafe entry gets the
name a writer would store (the text after the last `/` or `\`, else `attachment`). Its
payload moves to the nested `attachments/<ticket>/<attachment>/<name>` path from the nested or
legacy location, and `updated_at` advances. A payload moves only when the stored name is
already one on-disk component and the file is a regular file, never a symlink. A name
with `/`, `..` or an absolute path therefore renames the entry alone and touches no file.
A ticket is refused with no write when a new name would match another entry
(case-insensitively), an existing file at the target, or a legacy-layout file of that name.
The repair is idempotent: it finishes an interrupted repair whose payload already moved, and
a second run reports nothing to repair. The server maps the unsafe-name error to `409` with
code `unsafe_attachment_filename` and the same fix, never a catch-all `500`.

The corrupt-ticket listing reports such a ticket with `error_code: unsafe_attachment_filename`
rather than `invalid_ticket` (HS2-39CT3J). The app's ticket recovery panel then offers
**Repair Attachment Names**, which calls `POST /checkouts/{reference}/corrupt-tickets/repair-attachment-names`
with the listed path. MCP `hotsheet_repair_attachment_names` does the same with or without a
running server. Both run this same store-wide repair on the store holding that ticket, refuse a
ticket corrupt for any other reason with `409`, and return each repaired ticket's renames and
each refused ticket's reason.

HS2-6FP1KT adds four optional, backward-compatible provenance fields: opaque `batch_id`,
human-authored `batch_label`, `actor` (`identity`, `display_name`, and
`role: human|ai|system|unknown`), and `purpose: problem_evidence|correctness_evidence|reference|other`.
`system` identifies unattended Hot Sheet automation, while `unknown` remains reserved for
legacy/provider data whose provenance is genuinely unavailable.
One AI attach operation shares one batch id. Human clients may reuse the latest compatible
batch across separate upload gestures until a durable status-change activity starts a new
workflow round. Batch ids remain operation/provenance metadata: readers may coalesce
compatible implicit batches into one displayed round, and drag/drop regrouping can assign an
existing id or a fresh explicitly labeled group. A round number is derived UI presentation
and is never stored. Missing metadata—including legacy and external-provider attachments—is
presented deterministically as Legacy / Uncategorized; readers never infer authorship from
filesystem time.

Media attachments may also carry an `annotations` sequence. Each annotation has a stable
string `id`, a rectangle (`x`, `y`, `width`, `height`) normalized to the integer range
0–10,000, and optional `text`. Timed media additionally stores an inclusive
`start_ms`/`end_ms` pair; equal endpoints represent a point annotation. Missing
`annotations` remains equivalent to an empty sequence, preserving older HS2 files.
The optional `shape` object has a `type` of `rect`, `strike`, `freehand`, `arrow`, or
`insertion`. Omitted shape means `rect`. `strike` uses the top-level rectangle;
`freehand` has at least three `{x, y}` points and an optional `closed` boolean (true
by default); `arrow` has at least two points and optional `startHead` and `endHead`
styles (`none`, `open`, `closed`, `flat`, `openCircle`, `closedCircle`). Their defaults
are `none` and `closed` respectively. `insertion` has one `point`. Points use the same 0–10,000 coordinates. For point-based
shapes the top-level rectangle is the exact point bounding box, with a one-unit
minimum width and height; a point at 10,000 uses origin 9,999 on that axis. This
keeps the legacy rectangle fields useful for simple readers. Shape-bearing tickets
use `schema: hotsheet/v3-annotation-shapes`. Older binaries that know only the v2
guard reject these tickets with `upgrade_required` before they can rewrite and lose
shape data. A ticket keeps the v3 guard after its last shape is removed; tickets
that have never held a shape retain the v2 marker and unchanged file format.

The optional ordered `intents` list accepts `comment` (blue), `bug` (red),
`change` (orange), `insert` (green), `remove` (purple), `move` (teal), and
`question` (yellow). Empty or omitted means the shape default: rectangle and
freehand → `comment`, strike → `remove`, insertion → `insert`. An arrow defaults to
`move` when exactly one end is an open or closed arrowhead and the other has no head;
other end combinations default to `comment`.
The primary intent is the first listed intent different from the default, or
the default when none exists. Unknown nonempty strings are preserved unchanged
and have no assigned colour. Duplicate or blank entries are rejected. The
`text` field remains the Markdown note. Tickets with explicit intents use the
sticky `schema: hotsheet/v4-annotation-intents` guard, so v3 writers cannot
silently discard the list. CLI, server, and MCP annotation writes use the same
validation and activity notes list explicit intents.

Each persisted annotation batch also appends an `activity` note whose summary identifies
the attachment and whose Markdown body records added, updated, and removed shapes.
The annotation replacement and its activity note are one store commit, so readers never
observe metadata without the corresponding history entry.
The store validates every replacement batch for unique ids, shape point counts and bounds,
exact point bounding boxes, non-empty rectangles fully within the normalized media bounds,
and either no time range or a complete ordered pair. Invalid
batches change nothing; identical batches create neither a commit nor a note. CLI, MCP, and
server writes share this validation. The activity note records the supplied actor when one
is available.

An image attachment may also have `crop: {x, y, width, height}` in pixels of the
browser-oriented original. The rectangle must be at least 8 by 8 and fully inside a
decodable still PNG, JPEG, or WebP image; a full-image crop is stored as absence. The
original payload and all annotation coordinates remain unchanged. Normal attachment
reads derive the cropped rendition, while an explicit `original` route returns the
stored payload. A crop and annotation edit made together form one store commit and one
activity note. Tickets that have ever held crop metadata use the sticky
`schema: hotsheet/v5-attachment-crop` guard so older binaries cannot erase it. See
[the crop design](attachment-crop-design.md) for reader and provider behavior.

Tickets with nonstandard arrow heads use the sticky
`schema: hotsheet/v6-annotation-arrow-heads` guard. Standard arrows omit both head
fields and continue using the v3 shape guard unless another feature raises the version.

## 17.4 Rules the parser/serializer enforce

- **Round-trip stable:** parse → serialize is byte-idempotent for a canonical file
  (the migrator conformance test, [07](07-migration.md) §7.2.1, depends on this).
- **Unknown frontmatter keys are preserved** within a supported schema. An unknown
  guarded schema is rejected instead of being silently downgraded.
- **Field ordering** is canonical (stable key order) so diffs are clean and merges
  are predictable.
- **Markdown boundaries are explicit and collision-safe:** details and shared note
  text round-trip arbitrary Markdown; all other ticket strings are YAML scalars.
  JSON API/MCP representations use normal JSON string escaping. Renderers must escape
  raw HTML; the derived `worklist.md` also escapes Markdown syntax in ticket titles.
- **`status` and `priority` require recognized enum values.** An unrecognized
  value returns `ParseError::Yaml` (`invalid_ticket`). Store scans report the
  file as corrupt and leave its bytes intact. If either field is absent, the
  reader uses `not_started` for `status` and `default` for `priority`
  (HS2-7F8DGD).
- **`duplicate_of` presence** is tied to `close_reason == duplicate` (validation).
- **`group` is normalized, never fatal (HS2-PDSHNN, HS2-9KZSD4).** The stored value is a
  **group id**: exactly ten uppercase Crockford base32 characters (no `I`, `L`, `O`, `U`),
  named by the project's group registry (`<checkout>/.hotsheet2/groups/<id>.json`,
  [02](02-ticket-storage.md) §2.7.1). Reader rule: any other value is a _legacy name_
  written before group ids, read and kept as is until the explicit `group migrate`
  rewrites it; a legacy name that happens to be id-shaped reads as that id. A legacy name
  is trimmed, with each internal whitespace run collapsed to one space, and compares by
  its Unicode-lowercased form (`hotsheet_model::group_key`), so `Board Drag` and
  `board  drag` are one group. Writers reject a name holding a control character (line
  breaks and tabs included) or longer than 120 characters, and treat an empty name as a
  clear. The parser is tolerant: control characters read as spaces, an overlong name is
  truncated to 120 characters, a numeric or boolean scalar reads as its text, and a list,
  mapping, or `null` reads as ungrouped, so a hand-edited value never fails the ticket.
  The key is omitted when the ticket is ungrouped. It is an ordinary optional field, so it
  needs no schema guard: a reader that predates it keeps the key as an unknown
  frontmatter key and writes it back unchanged.
- **`milestone` and `due_on` are kept, never fatal (HS2-A820C1,
  [38](38-milestones.md) §38.2, §38.3).** `milestone` holds a milestone id (the group id
  shape) from the project's registry (`<checkout>/.hotsheet2/milestones/<id>.json`); an id
  the reading project's registry does not name is kept verbatim and read as an unknown
  milestone, never dropped. `due_on` is a calendar date `YYYY-MM-DD`; writers reject any
  other value (`invalid_due_on`), and writers without a registry accept only ids
  (`milestone_registry_required`). The parser keeps any scalar as trimmed single-line text
  (so a hand-edited value is preserved, and a `due_on` that is not a date is simply never
  due) and reads a list, mapping, empty text or `null` as unset. Both keys are omitted when
  unset and need no schema guard: files written before them read with neither, and an
  older reader keeps them as unknown keys. Neither changes `updated_at`, and the semantic
  merge resolves each as a last-writer-wins scalar.

## 17.5 Cross-references

- Storage narrative + tiering: [02-ticket-storage.md](02-ticket-storage.md)
- Index columns derived from these: [03-indexing-and-query.md](03-indexing-and-query.md) §3.3
- Assignment fields: [10-assignment-and-collaboration.md](10-assignment-and-collaboration.md)
- Legacy external provenance: [16-external-sync-interface.md](16-external-sync-interface.md) §16.9
- Implemented by `hotsheet-model`: [12-code-organization-and-testing.md](12-code-organization-and-testing.md) §12.2
