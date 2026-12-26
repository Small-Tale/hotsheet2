# 15. Cross-Tool Activity / Narration Interface

> **Status: Rich native stream, Announcer, and ticket highlights built (HS2-KP31ZE/HS2-4C68Y8/HS2-SW655F/HS2-5PSQJQ/HS2-G3HJZH).** A **tool-agnostic activity event stream** — the common
> interface the **Announcer** (narration + TTS) and a **timeline** consume, so
> narration isn't Claude-only like HS1's (which rode Claude's OTLP stream). Part of
> the "generalize a concern across every tool via a capability" theme (with `drive`
> [13](13-drive-transport-interface.md) and `metrics`
> [14](14-metrics-interface.md)). This is the event spec + mapping + build plan. The
> Announcer uses the retained checkout feed and live change stream.

## 15.1 The idea

Every AI tool "does things" while working — starts a ticket, edits a file, runs a
command, makes a decision, finishes. HS1 got these as narratable events only from
Claude. HS2 defines **one `activity` plugin capability** ([05](05-ai-tool-plugins.md)
§5.3): each tool maps its native signals into a common **activity event**, and any
consumer (Announcer, a live timeline, a "what happened" digest) reads that one stream.

## 15.2 The activity event

```jsonc
{
  "id": "01J9ZK…", // ULID (ordering + de-dup)
  "ts": "2026-08-19T14:03:11Z",
  "tool": "codex",
  "project": "01J9Z…",
  "ticket": "01J9ZK…", // ULID when attributable, else null
  "kind": "edit", // see the small vocabulary below
  "summary": "Edited resolveCommand.ts — added the {{aiCommand}} token",
  "detail": { "path": "src/…", "…": "…" }, // kind-specific, optional
  "importance": "normal", // low | normal | high  (narration emphasis)
}
```

A **small, closed `kind` vocabulary** (not free-form, so consumers can style/emphasize
consistently):
`turn_start` · `plan` · `edit` · `command` · `tool_call` · `decision` · `blocked` ·
`permission` · `note` · `ticket_status` · `turn_end`.

- **`summary`** is the one-line, human/narration-ready string (the tool or the host
  composes it). `detail` carries structured extras a timeline can expand.
- **`importance`** lets the Announcer pick what to speak (high always; normal in the
  full timeline; low is trace-ish) — the narration "emphasis" HS1 had, generalized.
- **`ticket` attribution** reuses the active-ticket tag (same mechanism as metrics,
  [14](14-metrics-interface.md) §14.2).

## 15.3 How each tool maps into it (the per-tool part)

The `activity` capability turns native signals → events; the host owns the stream:

- **Claude** — channel/hook events + the turn transcript: `PreToolUse` → `tool_call`/
  `command`/`edit`, `UserPromptSubmit` → `turn_start`, `Stop` → `turn_end`,
  `FEEDBACK NEEDED` → `note`/`blocked`. An interactive session in a Hot Sheet terminal is
  narrated through the hooks it already runs (HS2-5YCGH5, §15.8), not only driven turns.
- **Codex** — the app-server **turn transcript** (docs/121 already emits
  start/item/end) maps directly: items → `edit`/`command`/`decision`, end → `turn_end`. An
  interactive Codex session in a Hot Sheet terminal is narrated from its rollout file
  (HS2-WH40WD, §15.8).
- **ACP** (OpenCode/Goose) — `session/update` payloads carry tool-use + text → the
  same kinds; `stopReason` → `turn_end`.
- A tool that exposes **nothing** narratable omits the capability (absence = the
  signal). It can still show coarse **busy/idle** from the drive's `TurnEvent`
  ([13](13-drive-transport-interface.md) §13.4) — see §15.5.

## 15.4 Live vs. digest (two consumer modes over one stream)

- **Live** — the Announcer/timeline subscribes to the event stream as it arrives
  (mid-task narration, the live PIP). Rides the same WebSocket bus as everything else.
- **Digest** — an after-the-fact summary of a window (a completed ticket, "since I
  last looked") is **computed from the stored events**, not a second pipeline. So live
  and digest are the same data, different read.
- **Storage:** activity events are **derived/ephemeral-ish** — persist a bounded
  recent window (the event day plus the preceding 13 calendar days, like metrics raw JSONL
  [14](14-metrics-interface.md) §14.3) so a digest can look back; recording a new day
  automatically ages out older files. The _durable_ record of "what
  happened" is the ticket's **notes + git history**, not this stream.

### 15.4.1 Project activity digest (HS2-D33WPH)

A periodic, deterministic digest of one store's activity over a window `[since, until)`;
no AI turn writes it (maintainer choice, 2026-12-17). `hotsheet_index::digest::build` reads
the index and the notes of tickets updated in the window:

- **What happened:** tickets created (count), completed and verified in the window, and new
  bugs.
- **Decisions to re-review:** notes created in the window that record selected choices,
  with every answered question and every chosen option (HS2-JK134R). The digest reads the
  shapes the reply composer writes: one or more `Selected choice:` / `Selected choices:`
  blocks (a bold question line just before a block names it), and a multi-question reply
  (a note answering a feedback request) that opens with `**Question?**` lines, each followed
  by its chosen options. An option that opens with a bold label reads as that label. JSON
  keeps `choice`, the first option, beside `answers: [{question, options}]`.
- **Main CI (HS2-JK134R):** finished runs (`success`, `failure`, `cancelled`) on `main` or
  `master` that a checkout linking the store reported, whose finish time (or, without one,
  the report of the finished run) falls in the window, oldest first; a run two checkouts
  reported is listed once. They come only from the machine-local CI status cache
  (`<machine home>/ci-status.json`, `docs/32-notifier-plugins.md` §32.8.5): the scheduled
  digest reads the server's runs, and the CLI reads the same file with the checkout registry.
  Nothing is fetched. The cache keeps only the newest run per checkout, branch and workflow,
  so a window with several runs of one workflow lists only the newest (HS2-MBJKR9). Without a
  cache or a linked checkout the section is absent.
- **Now:** open tickets waiting on you (feedback needed), and started work under a live
  claim whose ETA has passed by the window's end. An expired lease is not counted as
  overdue.

Policy changes (integration strategy allow and withdraw, development strategy, guidance
sections) are not listed: no durable, timestamped local record of them exists yet
(HS2-D0FNH1).

A window with no activity is empty (`Digest::is_empty`), even when work waits or is
overdue or main CI ran, so a scheduled digest is not sent for it. `hotsheet-cli -C <store> digest --since
<24h | 7d | YYYY-MM-DD | RFC 3339> [--until …] [--json]` prints it as text or JSON.

**Schedule and delivery (HS2-0JTWR2).** Each project sets its own schedule in the shared
setting `digest.schedule`. It is absent by default, which means no digest, or one of:

- `{"every": "24h"}`: hours or days, at least one hour;
- `{"daily": "09:00"}`;
- `{"weekly": {"day": "mon", "at": "09:00"}}`;
- `{"monthly": {"day": 1, "at": "09:00"}}`: a day past the month's end means its last day.

Calendar times read in the project `time_zone`. A wall time that a daylight-saving gap
skips still yields that day's digest. Every writer validates the value
(`hotsheet-cli settings set digest.schedule '<json>'`), and only the shared scope is
accepted.

The notification router's existing once-a-minute local tick checks each hosted store's
linked checkouts; there is no other timer and no network polling.

- **First look:** only records a baseline.
- **When due:** builds the digest for `[last_sent, now)` and dispatches it as the `digest`
  notification event. Notification rules select it like any other event. A digest missed
  while the server was down goes out once, covering the whole gap.
- **No activity:** nothing is sent, and `last_sent` still advances.

`last_sent` and the last 10 sent digests per checkout are stored in the machine home
(`digests/<checkout>.json`). They are written before dispatch, so a crash skips one digest
rather than repeating it.

Not built yet:

- main CI outcomes, policy changes, and every option of a multi-question answer
  (HS2-JK134R);
- the in-app Digest view (HS2-5C5JC6).

## 15.5 How it composes with the other seams

- **Drive ([13](13-drive-transport-interface.md)):** `TurnEvent` (Busy/Idle/Done) is
  the _coarse_ signal; `activity` is the _rich_ one. A tool with a drive but no
  activity capability still narrates at the coarse level ("Codex is working / finished
  ticket X"). Activity enriches when available.
- **Metrics ([14](14-metrics-interface.md)):** a `turn_end` activity pairs naturally
  with a usage event; the Announcer can say "finished — 24k tokens, $0.04."
- **Connection registry ([05](05-ai-tool-plugins.md) §5.6):** events are tagged by
  connection, so a multi-connection / worker setup narrates per source.

## 15.6 Consumers

- **Announcer (HS2-5PSQJQ, HS2-A93BHS, HS2-6PZ35D, HS2-BS0XFK, HS2-51X25Z)** — a toggle in the left sidebar
  toolbar opens and closes the announcer. While the sidebar is shown, the open
  announcer docks in its footer below the drive row, under a separator that drags
  or arrow-keys its height (144–480 px, kept per device in local storage). While the
  sidebar is hidden (collapsed, a closed phone drawer, or a mode without the rail),
  it shows as a compact picture-in-picture card instead. Either attached place has a
  Pop Out control and no close button (the toolbar toggle hides it). Popped out
  (HS2-51X25Z), the announcer is a persistent floating Kerf `PinnablePopoverSurface`
  (no Pin toggle, no Close) that drags by its title, moves with the arrow keys,
  resizes from its corner, and stays inside the window; its header has Expand/Shrink,
  shown only while detached, and Reattach, which returns it to the sidebar. The
  detached state and the floating position and size are kept per device in local
  storage and survive reloads; Expand applies a larger size preset from the current
  position. Its controls are
  two Kerf toolbar groups (HS2-EYW4H8, HS2-YF8P38): playback (previous, play, next)
  at the start and the icon-only Live and Audio toggles at the end, with any extra
  width between them. The toggles show on and off through pressed chrome and
  `aria-pressed`, and Audio's icon switches between volume and muted. Both carry the retained
  cross-project digest, live narration over the change stream, a bounded reel stepped
  with previous and next (the expanded surface shows no history list and gives its height
  to the current item, HS2-7YD7S9). The shown item renders as Markdown through the
  shared note renderer, so commands and code are monospaced (HS2-YJK0G9). An utterance about a
  different project than the one said before it, and the first utterance after the announcer opens,
  names its project first: "For Hot Sheet 2, I pushed changes to main." Utterances about the same
  project follow without it; the shown item is unchanged, since its header already names the project
  (HS2-MR8GA4, `clients/web/src/announcer-utterance.ts`). The agent speaks for itself (HS2-G3HJZH):
  spoken text says "I" and "my", never the tool's name ("I pushed changes to main", "I am blocked:
  …", "My sub-agent: …"), and prose that opens with the tool's name is turned to the first person.
  The shown text keeps the tool's name. Speech
  never reads a literal command (HS2-R5Q2GY): the client derives a deterministic spoken
  summary. A command event becomes what it does, as specifically as can be said without reading
  the command (HS2-RKYCTP). Wrappers are unwrapped first: a shell running a script (`zsh -lc '…'`,
  `bash -c …`, `sh -c`, `eval`, quoted or, as Codex's argv once arrived, unquoted, and nested), env
  assignments and `env`, `sudo`, `time`, `nohup`, `nice`, `timeout N`, `xargs`, package runners
  (`npx`, `npm exec`, `pnpm dlx`, `bunx`) and environment runners (`uv run`, `bundle exec`), so the
  announcer never says "ran zsh". A compound line is split at unquoted `&&`, `||`, `;`, `&`, `|` and
  parentheses, shell housekeeping (`cd`, `export`, `echo`, `set`) and pipe filters are dropped, and
  the two most important distinct phrases are said in the order they ran ("I committed changes
  and pushed changes to main"). A script is named by what its name says it does
  (`node scripts/test-quiet.mjs` "ran the tests"). When the tool reports the exit code (Codex
  records it), a test run says "and they passed" or "and they failed", and any other failed command
  adds "and it failed". Phrases name the test
  runner ("ran the Rust tests", "ran the browser tests"), the Git operation ("reviewed the
  changes", "pushed changes to main"), the ticket action ("claimed a ticket", "completed a
  ticket"), a file read, written, or deleted by its base name ("read notes.md"), and a search by
  its word when the pattern is a plain word. An unknown program is "ran <program>"; only an empty
  or unreadable line is "ran a command".
  A tool-call event whose summary is the default (`<tool> called <name>`) is spoken by what
  the tool does (HS2-NKE7RB): Hot Sheet's MCP tools by their ticket action ("updated a
  ticket", "claimed a ticket"), built-in agent tools by their effect ("read a file", "searched
  the web", "started a sub-agent"), another MCP server by its name ("used github tools"), and
  any other plain name as words; a custom tool-call summary keeps its prose. Paths, flags, quoted arguments, and code are never
  spoken.

  **Editorial policy (HS2-RKYCTP).** The announcer edits the stream before showing or saying it,
  like a sports announcer calling the plays and summarizing the footwork
  (`clients/web/src/announcer-editorial.ts`, pure and deterministic). Each event is a _headline_ or
  a _routine step_. Headlines are said on their own as soon as they arrive: any event with `high`
  importance; tests and project checks (with pass or fail when reported), lint, type, and format
  checks, builds, and dependency installs; commits, pushes, merges and rebases, and opening or
  merging a pull request; claiming, creating, releasing, completing, or changing the status of a
  ticket; starting a sub-agent, asking a question, or finishing a plan; turn end, plan, decision,
  blocked, permission, and ticket status events; any failed command; and other prose that reports a
  failure or error. Everything else is routine: reading, searching, listing, Git status, diffs and
  logs, edits and file changes, reading or noting tickets, other programs and tool calls, and notes.
  Consecutive routine steps from one agent (project, tool, and session) fold into one entry for up
  to 45 seconds from its first step, said once by intent: edits first by file name ("edited reel.ts
  and speech.ts", or "edited 4 files"), then exploring ("looked through the code for overlay"), then
  ticket reading, then up to two other distinct phrases, with anything further counted ("took 2
  other steps"). A headline from the same agent closes its open group, so the summary is said just
  before the headline; another agent's events never close it. The folded entry still shows its
  summary over a list of the steps it folded (up to 12, then a count), each with its precise
  command. A lone routine step keeps its own text and speech. Entries keep the reel's time order and
  a growing group keeps its first step's key, so the shown entry stays selected. Live narration takes
  each entry once, when it is settled: a headline immediately and a group when a headline closes it
  or its window ends, using a runtime timer that exists only while live narration is on. It says
  only headlines (HS2-G3HJZH): routine entries, folded or alone, and turn start and turn end events
  are minutiae, so live mode shows them as it passes but does not say them; Play still says the
  shown entry on request. Entries
  already shown when live narration starts, and retained history, are not repeated. Clear history
  resets the edit. Ticket highlights (§15.6.1) are headlines of their own, never folded, shown as
  their structured line and said as the server worded them, and live narration says one only when
  the server's importance score selected it. Since highlights tell the ticket story, ticket commands
  guessed from a tool's command line ("claimed a ticket") and builds and installs that did not fail
  are shown but not said live; tests and checks, failures, commits and pushes, permissions,
  questions, and blocks are said. Other events keep their prose,
  with inline code read as a short name or "a command", and code blocks and links
  replaced by plain words. A default edit summary is read by file name,
  browser speech or a configured server provider. The macOS server offers a local
  `macos-say` provider. A settings menu beside the toggles (HS2-PRCC6V) chooses the
  engine, a voice for the page's language (up to 24), the speed (0.75×–2×, applied as the utterance rate or audio playback
  rate), and **Clear history**, which hides activity recorded up to the newest shown
  item on this device. Engine, voice, speed, and the cleared mark are kept per device
  in local storage. Browser voices come from `speechSynthesis.getVoices()`; a server
  engine's voices come from the authenticated `/tts/voices` route, read when the
  announcer opens or the engine changes (HS2-CEZVSE). An engine that lists no voices
  offers only its default voice. Long entries keep the same engine and voice across consecutive
  requests of up to 10,000 UTF-8 bytes, played one at a time. Stopping narration or leaving the entry cancels
  the sequence (HS2-3K5CDJ). The overlay has no separate close button. While the sidebar
  is collapsed the toggle follows it into the workspace toolbar. A phone keeps it,
  like Standby, in the overlay rail, leaving the one-row toolbar to search. Edit events carry
  path, operation, and optional file count;
  native patch and old/new text are excluded from retained and live activity. An
  explicit **View current diff** action calls the authenticated
  `POST /checkouts/{reference}/activity/current-diff` endpoint with a file path.
  The response is the checkout's current tracked working-tree diff against `HEAD`,
  not a historical reconstruction of the event. It is capped at 64 KiB with a
  `truncated` flag, has `Cache-Control: no-store`, and is never written to activity,
  logs, or browser persistence. Invalid paths, traversal, and symlink escapes are
  rejected. An empty diff means the file has no current tracked change; untracked
  files have no diff against `HEAD`. The browser clears the response on selection
  changes, close, and disposal. Historical native patch review would require a
  separately approved short-lived content channel.

- **Timeline** — a per-ticket / per-session "what happened" view, reads the stored
  window. (A natural, cheaper first consumer than full TTS.)

### 15.6.1 Ticket highlights (HS2-G3HJZH)

> **Built (HS2-G3HJZH).** The maintainer chose templates over structured ticket data as the source,
> rewritten by an AI into conversational speech with a template fallback and an off switch, and asked
> for an AI importance criterion favoring highlights, test and task completions and failures, and
> permissions and questions ("maybe using some kind of lighter AI classifier", read as a small,
> cheap model).

The tool stream says what an agent did step by step; a person wants to hear what the work reached.
Those highlights live in ticket writes, so the server produces them
(`crates/hotsheet-server/src/announcer_milestones.rs`, pure logic in
`crates/hotsheet-ticketing/src/announcer_milestones.rs` and `announcer_ai.rs`):

- **Source.** One subscriber watches the change bus for ticket writes from the server, the CLI, and
  MCP (through the store watcher) and compares each changed ticket with what it saw before: status,
  started phase, and blocked state (seeded from each store's index at startup), and seen note and
  follow-up ids (a ticket first seen later counts only notes and follow-ups created after its store
  was seeded). The startup cutoff is when the subscriber starts, even while the worker seeds those
  stores in the background. If the first read already reflects a queued status update, a generated
  status transition recorded since subscription supplies its prior status (HS2-XH9EVB).
  Only AI work is narrated, because the agent speaks for itself: a note counts when its
  author role is `ai`; a status, phase, or block counts when the transition's own activity note is
  AI-authored or, with no authored note, while a worker holds the claim.
- **Highlights.** Started; initial thoughts (a `## Preliminary thoughts` note); progress (any other
  regular note, by its `note_summary`, else its first line of prose); a question (a
  `feedback_needed` note); a follow-up created; blocked; testing (`initial_testing`); waiting on CI
  (`final_testing`); completed. A store's highlights are gathered until it has been quiet for 4 s
  (at most 15 s) and coalesced per ticket: initial thoughts replace a bare start, follow-ups join the
  note written with them, and a completion takes its note's summary and replaces the test phases.
- **Templates.** The shown line is structured Markdown ("Started **HS2-QXVHPB** Code organization.
  Initial thoughts: …"). The Announcer displays the complete selected note summary or first prose
  line, title and blocked reason. The card scrolls as needed. Template speech uses the same text
  (HS2-BMAW2B). The spoken line is first person with the ticket's title and short slug,
  modeled on the maintainer's examples: "I started investigating a ticket focusing on Code
  organization (QXVHPB). My initial thoughts: …", "An update on … (QXVHPB): … I've created a new
  ticket (123456) for …", "I have a question about … (QXVHPB), when you have a moment: …", "I
  finished … (QXVHPB).". The client adds "For {project}," on a project change (HS2-MR8GA4).
- **Importance.** Each highlight gets a 0–100 score; at 50 or more live narration says it, below it
  is shown but not said. With AI importance on, one prompt per batch (at most 8 highlights) asks the
  person's AI tool for the scores; otherwise, and whenever a call fails, times out, is refused by the
  budget, or returns an unusable reply, a rule scores it: question 95, blocked 90, completed 85,
  initial thoughts 75, follow-up 70, progress 55 (a failure word lifts it by 25), waiting on CI 45,
  started 40, testing 30; follow-ups add 10.
- **Wording.** With AI wording on, one prompt per batch of the highlights that will be said asks for
  one first-person line each. AI prompts use excerpts of at most 200 characters per fact and 320 of
  the template speech. A line is kept only when it is plain, at most 320 characters, in the
  first person, and still names the ticket and each follow-up by its short slug; otherwise the
  template line is said.
- **Recorded.** Each decided highlight is an activity event (`ticket_status`, `plan`, `decision`, or
  `blocked`, with the ticket set) recorded through the rolling store and the live bus, so digest and
  live narration share it. `summary` is the shown line. `detail.highlight` names its kind (HS2-HR13S8).
  New events also carry the legacy `detail.milestone` alias for older clients. The browser
  reads old records with only the legacy field. A dual-field event remains one activity event
  with one `candidate` id, so replay and speech retain their existing deduplication.
  Other detail fields are `slug`, `title`, `note_summary`, `follow_ups`, `spoken`,
  `speak`, `score`, `scored_by` (`ai` or `rules`) and `worded_by` (`ai` or `template`).
- **The model call.** The person's signed-in AI CLI (no API key): the first installed tool plugin
  that declares a structured call (`drive.structured_call_args`, docs/05 §5.1; HS2-17NWC1). Claude
  declares it, the same way `npm run commit:msg` reaches signed-in Claude: `claude -p <prompt> --model
claude-haiku-5-5 --output-format json --json-schema <schema>` with a short system prompt, no
  tools, no MCP servers, hooks disabled, slash commands off, and no saved session, in a private empty
  directory with Hot Sheet's server and worker variables removed. Each call is killed with its
  process group after 20 s. One worker thread decides every batch, so at most one call is in
  flight; at most 30 calls run per rolling hour; a failed call pauses AI for 10 minutes; scores and
  lines are cached by highlight id, so a write observed twice never asks twice. No call runs in a
  test process (`HOTSHEET_AI_TOOL_PROBES=off`), while the Announcer feature is off, or while both
  switches are off. Codex parity is a follow-up (HS2-G3HJZH notes).
- **Switches.** `announcer.ai_importance` and `announcer.ai_rewrite` are machine-wide settings
  (`${HOTSHEET_HOME}/settings.json`), both on by default, read and written with `GET`/`PUT
/announcer/settings`, `hotsheet-cli settings set announcer.ai_importance false --scope global`, or the
  Announcer settings menu's **Highlights** submenu (**AI importance**, **AI wording**), which reads
  them when the announcer opens. Off, the rule score and the template line are used.
- **Privacy.** A prompt carries, per highlight, only its kind, the ticket's short slug and title,
  the note's one-line summary (or a blocked reason), and follow-up short slugs and titles. Note
  bodies, ticket details, paths, commands, and attachments never leave the store for this. Those
  titles and summaries do reach the person's own AI tool and its provider while either switch is on;
  turning both off keeps them local.

## 15.7 Durable milestone distillation

> **Built (HS2-3GRNZW):** `ticketing::activity_distillation` selects meaningful,
> bounded windows from the normalized stream and may turn them into shared `activity`
> notes. It is disabled by default and consent comes exclusively from the machine-local
> `activity_distillation` settings object; global/shared settings cannot enable it.
> When an event identifies a project, the server resolves that exact checkout and reads
> its local project settings; it does not infer a checkout from the ticket store. Pipeline
> state is isolated by checkout plus store, including when several checkouts share a store.

Candidate selection is deterministic: meaningful decisions, explicitly changed plans,
blocked/unblocked transitions, three edit/command events by default, a substantive turn
ending, or a ticket-status change after substantive work. Start/end chatter, duplicate
events, lone status events already represented by the status timeline, and ordinary
low-signal plans do not create candidates. Windows are capped (64 events by default),
and a bounded 2,048-id cache prevents completed-window replay from seeding another note.

The `LocalActivitySummarizer` boundary receives only `DistillationRequest`: event ids,
closed kinds, sanitized tool ids, and allow-listed ticket statuses. Raw event summaries,
prompts, command strings/output, paths, and file contents are absent from the type. A
local adapter can return a concise note, suppress a candidate, or fail; failure may use
the deterministic count-based fallback only when `deterministic_fallback: true` is
explicitly set (it defaults false). Returned notes are
single-line-normalized and bounded to 500 characters.

Each candidate hashes version + ticket + session + every ordered event id + count. That
provenance produces both an embedded marker and the caller-generated note ULID passed
through the provider-neutral `TicketProvider` boundary. Retries find the marker/id;
concurrent git clients converge through the existing note-by-ULID semantic merge.
Provider adapters whose remote service chooses note ids must persist/recognize the
caller-generated id as their idempotency key. The client keeps the marker in stored note
text for idempotency and editing, but omits the trailing marker from rendered activity
prose (HS2-2V52Z6).

Distilled notes persist the adapter result as both their complete note text and optional
durable Timeline summary. AI-authored activity notes outside distillation likewise send
`note_summary` with the full Markdown body in one update; the headline is plain-text,
single-line, outcome-oriented, and preferably at most 80 characters. Presentation never
calls a summarizer: missing metadata uses a deterministic bounded first-line fallback.

The built-in `deterministic` adapter runs locally beside the activity sink. An Apple
client selects `apple_foundation_models`, consumes the same live/digest stream, maps the
serializable `DistillationRequest` to its on-device Foundation Models session, and sends
the returned text through `distill`/`write_distilled_note`. Apple frameworks are thus a
client adapter, never a server dependency; other clients can inject another
`LocalActivitySummarizer` or leave the feature disabled.

### 15.7.1 Bounded stream ingestion

- **Importance heuristic — shipped:** default mapping from `kind` → `importance`,
  overridable by the producer.
- **Volume/rate — shipped (HS2-26M48F):** the host admits at most 128 ordinary events
  per active session turn. Once exhausted, it preserves a separately bounded allowance
  of up to eight late events for each critical milestone kind (permission, decision,
  blocked transition, and ticket status), drops the remaining burst, and emits one
  deterministic `summary` event with exact per-kind counts immediately before `turn_end`.
  The boundary is applied before both persistence and live broadcast, so disk and clients
  see the same bounded sequence. `turn_end` always passes and resets the turn budget.
  At most 256 unfinished sessions are retained in memory; least-recently-used abandoned
  state is evicted. Repeated starts cannot reset an unfinished turn's budget.
- **Raw conversation stream — shipped (HS2-060HQJ):** raw `TurnEvent`s use a separate
  per-turn client admission guard before the replay ring: 128 ordinary output/native
  events, eight late permission/usage events per kind, an exact dropped-count coalescing
  notice, and an always-preserved terminal `done`. A single output chunk is capped at
  65,536 characters, and an oversized native payload becomes a bounded truncation marker.
  This protects live transcript consumers without changing the
  independently persisted, semantically mapped activity sequence above.

## 15.8 Build plan (follow-ups)

- HS2-70 (this) = the spec.
- **Shipped (HS2-KP31ZE) — the interface + storage + first consumer:**
  - The **event model** — `ticketing::activity::{ActivityEvent, ActivityKind, Importance}`
    with the closed kind vocabulary, a `kind → default_importance` heuristic, and a host
    `default_summary` composer (a tool may override, §15.7).
  - The **bounded rolling store** — `record` / `read_recent` / `prune_before` over
    `activity/recent/<YYYY-MM-DD>.jsonl` (per-device, gitignored — like metrics raw,
    §15.4); recording automatically removes files outside the 14-day calendar window.
  - The **timeline** consumer — `activity::timeline(store, TimelineFilter)` (by
    ticket/session/min-importance, most-recent-capped), exposed as `GET /activity` and, for
    one served store, `GET /stores/{store_id}/activity` (HS2-82A7A7); plus
    `POST /activity` to ingest an event (server stamps id/ts, defaults summary/importance).
  - The **`activity` plugin capability** — `Manifest.activity = ActivitySpec{source}`;
    codex declares `source="codex-transcript"`, claude `source="claude-hooks"`.
  - The **mappers** — `activity::claude_activity` (from the PreToolUse/UserPromptSubmit/Stop
    hook JSON — the real shape the permission hook already receives) and `codex_activity`
    (from transcript items, lenient — the exact codex item vocabulary wants live
    confirmation, like the usage mappers). Both sample-tested.
- **Shipped (HS2-4C68Y8) — core live stream:** every recorded event is published as
  `ChangeEvent { kind: "activity", activity: <full event> }` on the host channel (socket and
  long poll; the legacy `/ws/sync` was removed by HS2-WFNQKA). The server-hosted drive emits coarse `turn_start`, `permission`,
  and `turn_end` events attributed to the active store, ticket, tool, and session; the
  same event is persisted before broadcast, so live and digest consumers cannot drift.
- **Shipped (HS2-SW655F) — rich native drive events:** Codex 0.152.1
  `item/completed` notifications stream their completed `commandExecution`, `fileChange`,
  `plan`/`reasoning`, MCP/dynamic/collaboration tool, web-search, and image-view items.
  Reasoning, decision, and plan items become public activity only when Codex supplies a
  nonempty public text or summary. Private/encrypted reasoning with an empty public summary
  is omitted rather than rendered as a content-free decision milestone.
  Claude Code 2.1.258 runs with hook lifecycle events enabled and projects authoritative
  assistant `tool_use` blocks into the same `PreToolUse` payload contract consumed by
  `claude_activity`. Both become tool-neutral `NativeActivity` turn events, then the
  server maps, attributes, persists, and broadcasts them through the existing activity
  sink. Sanitized version-pinned cassettes replay in ordinary CI; credentialed drift
  checks remain explicitly ignored and environment-gated. Native payload capture does
  not create durable ticket notes or summarize content (HS2-3GRNZW owns that policy).
- **Shipped (HS2-RGMJSP) — Claude results, sub-agents, and background tasks:** the Claude
  stream channel maps each `user` `tool_result` block to a `PostToolUse` (or, for
  `is_error`, `PostToolUseFailure`) payload naming its `tool_use_id` and tool, which finishes
  the in-flight call ([13](13-drive-transport-interface.md)) and is not itself timeline
  activity. Records carrying a non-null `parent_tool_use_id` belong to a Task/Agent
  sub-agent: their text becomes a bounded (280-character) `SubagentMessage` Note
  ("claude sub-agent: …") instead of main reply text, and their tool calls keep the
  `parent_tool_use_id`, are summarized with a "(sub-agent)" suffix, and never open their own
  in-flight call. Background-task `system` records (`task_started`, `task_progress`,
  `task_notification`) become `TaskNotification` Notes ("claude background task completed:
  …"); other `system` records (init, compaction, `background_tasks_changed`) stay silent,
  and `task_updated` (a bare status `patch` sent just before the matching
  `task_notification`) is skipped so a finished task is narrated once. A live Claude Code
  2.1.302 capture (HS2-NTP52W,
  `crates/hotsheet-ai-drive/tests/fixtures/claude-2.1.302-stream-subagent.json`) confirmed
  these shapes and pins them beside the original synthetic cassette. The sub-agent tool is
  `Agent`. It runs in the background by default: its `tool_result` ("Async agent launched")
  arrives at once, and sub-agent records also carry `agent_id`, `subagent_type`, and
  `task_description`. Task records carry `tool_use_id`, which the payload keeps. Claude can
  end a turn's first `result` while background work still runs. It then starts its own
  follow-up turn (a new `system init`; `result.origin.kind = "task-notification"`) whose
  reply belongs to the same single-turn process, so the channel drains it
  ([13](13-drive-transport-interface.md)).
- **Shipped (HS2-3GRNZW) — opt-in durable distillation:** bounded deterministic
  milestone windows, privacy-safe serializable summarizer requests, a pluggable local
  summarizer boundary, deterministic fallback, and provenance-derived idempotent
  activity-note writes. The server supplies only the optional deterministic adapter;
  Apple Foundation Models remains an on-device client adapter.
- **Shipped (HS2-5PSQJQ, HS2-A93BHS):** the Announcer UI and local speech choices
  consume retained and live activity. Edit content is fetched only on demand as a
  bounded current checkout diff; retained activity contains metadata only.
- **Shipped (HS2-5YCGH5) — interactive Claude terminal sessions:** before, only turns Hot
  Sheet drives produced activity, so the Announcer stayed silent through interactive
  terminal work. Claude Code in a Hot Sheet terminal already runs `hotsheet-cli
permission-hook` for `PreToolUse`, `UserPromptSubmit`, and `Stop` (§5.7 of
  [05](05-ai-tool-plugins.md)), so no new hook is installed:
  - a `PreToolUse` that is not part of a question is reduced by the hook to the event, session,
    tool name, sub-agent parent, and the tool input's `command` and `file_path`/`path` (never
    file contents or edit strings) and sent to `POST /terminals/{id}/claude-activity`;
  - turn boundaries come from the `claude-turn` report the hook already sends, so the server
    records `turn_start` (not for a repeated prompt) and `turn_end` (once per Stop, not for a
    failure) without a second request;
  - the server accepts only the session connected to that terminal, maps with
    `claude_activity`, and records to the terminal's project store attributed to the session,
    checkout, and the terminal worker's claimed ticket, under the per-turn volume admission
    (HS2-26M48F). A Hot Sheet-driven headless session (`HOTSHEET_CLAUDE_PRETOOLUSE`) forwards
    nothing, since its turn already records activity. No terminal or no reachable server sends
    nothing, and a failed report never changes the hook's decision.

  Interactive Codex sessions and sessions outside Hot Sheet terminals are HS2-WH40WD.

- **Shipped (HS2-WH40WD) — interactive Codex terminal sessions:** Codex has no per-tool hook,
  so the rollout watch that already follows a Hot Sheet Codex terminal's session for halts and
  usage (HS2-CYHAWB) also narrates it. Each `item_completed` `CommandExecution`, `FileChange`,
  and `McpToolCall` (codex-tui 0.167.2) is projected to the item `codex_activity` maps: the
  command line (bounded to 400 characters), the changed paths (bounded to 50), and the tool's
  server and name. Diffs, file contents, command output, tool arguments, reasoning, and agent
  messages are never projected. `task_started` narrates `turn_start` and a `task_complete`
  without an error `turn_end` (an error halts the terminal as before). Records written before
  the session reported are history and are not narrated. Events are recorded to the turn's
  project store, attributed to the session, checkout, and the turn's claimed ticket, under the
  same volume admission.

  **Sessions outside Hot Sheet terminals are not narrated (decision, HS2-WH40WD).** Such a
  session never reports a terminal connection, so it has no trusted session identity and no
  claimed-ticket attribution; narrating it from the working directory alone could mix in
  unrelated sessions on the machine. Revisit if external sessions gain a connection handshake.

## 15.9 Cross-references

- The `activity` plugin capability: [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.3
- Coarse busy/done it enriches: [13-drive-transport-interface.md](13-drive-transport-interface.md) §13.4
- Pairs with usage events: [14-metrics-interface.md](14-metrics-interface.md)
- Announcer decision: docs/11 area 26 (HS2-48)
