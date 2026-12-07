# 39. Automation rules

Automation rules let a project process new tickets automatically. Built-in grouping is
one rule ([35](35-ticket-groups.md) §35.8). A project can add more rules that triage new tickets
with an AI or start an AI session for them. The design is HS2-S54KA4 (Design v1 and the
maintainer's decisions of 2026-12-07); the engine and headless API are HS2-RTPZFT.

## 39.1 Rules (HS2-RTPZFT)

A project's rules are the shared, committed project setting `automation_rules`: an ordered list
of at most 20 rules. Each rule has:

| Field     | Meaning                                                                                                                                    |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `id`      | Unique in the project: 1–64 lowercase letters, digits or `-`. `group-new-tickets` is reserved.                                             |
| `name`    | One line, at most 80 characters. Shown in Settings › Automation and in the notes the rule writes.                                          |
| `enabled` | On by default.                                                                                                                             |
| `when`    | A ticket search in the saved-view query language, such as `tag:ux-review` or `type:bug AND NOT has:group`. Empty matches every new ticket. |
| `action`  | `{"kind":"triage","instructions":…}` or `{"kind":"session","command_id":…,"mode":"background"\|"terminal"}`.                               |
| `ai_tool` | Optional. Without it, the project's ordered AI tools and their backups are used.                                                           |

A rule list that breaks any of these limits is refused whole, and nothing is written.
Rules are shared-scope only; a machine-local or global value is refused.

The built-in **Group new tickets** rule is not stored in `automation_rules`. It is the
`auto_group_new_tickets` setting and keeps the behavior described in [35](35-ticket-groups.md)
§35.8. The client lists it first (HS2-Q60S9A).

## 39.2 Running rules on new tickets

- **Which tickets.** Every new ticket in one of the project's Git stores, using automatic
  grouping's definition of new: a server write's `created` event, or an external write the
  watcher reports for a ticket created in the last 10 minutes. Trashed and moved tickets are
  never offered. A ticket is considered at most once per server run, so a rule's own writes
  never trigger rules again.
- **One turn per rule per burst.** New tickets are coalesced per store for 3 seconds. Each
  enabled triage rule then runs, in list order, on the tickets its search matches (at most 20 per
  turn). Each rule reads the tickets again first, so a later rule's search sees an earlier
  rule's changes.
- **Triage.** The private turn receives the rule's instructions and each ticket's slug, title,
  category, priority, status, Up Next state, tags and the first 1,200 characters of its details.
  The AI may change any triage field. The maintainer chose not to have a per-rule allowed-changes
  list (HS2-S54KA4 feedback). The reply is JSON only:
  `{"changes":[{"slug":…,"add_tags":[…],"priority":…,"up_next":…,"status":…,"category":…,"reason":…}]}`.
  - Tags are only added, never removed. A tag must be one word of at most 60 characters, and at
    most 8 are added per ticket.
  - `priority` is one of `highest`, `high`, `default`, `low`, `lowest`.
  - `status` moves a ticket between Not Started and Backlog only, and only while the ticket is
    still in one of them.
  - `category` must be one of the project's categories.
  - Unknown tickets, repeated entries and unusable fields are dropped individually.
- **Writes.** The remaining changes are written as one ordinary update by the system actor
  `hotsheet-automation`. A note from the same actor names the rule, each change, and the AI's
  reason.
- **Failures.** If no AI tool is available, the turn fails, or it runs past three minutes, the
  rule writes nothing and the server logs the skipped tickets. A reply that is not the expected
  JSON is passed to the next configured backup tool.

### Session rules (HS2-DFC0T3)

- **Start.** For each new ticket a `session` rule's search matches, the server starts an AI
  session with the rule's saved AI command, through the same path as running an AI command on a
  ticket: the project's ordered tools with their backups (only the rule's AI tool when one is
  set), and the same claim fence. The session claims that exact ticket and receives the command's
  prompt followed by a line naming the rule and the ticket (`$hotsheet` and that line when the
  command has no prompt). Nothing is created; the matched ticket is the one worked.
- **One session per ticket.** Only the first matching session rule, in list order, starts a
  session for a ticket. Triage rules before it still apply first.
- **Notes.** A note from `hotsheet-automation` records that the rule started a session, naming
  the command and AI tool, or that it could not, with the delivery's reason code (no AI tool, the
  ticket already claimed, and so on). Delivery failures after the session started are noted and
  the claim is released, as for a manual AI command run.
- **Only AI commands.** A rule naming a missing command or a program or shell command starts
  nothing and notes why. The dialog's Command list offers only AI commands.
- **New Terminal (HS2-NEHY0F).** A rule saved with `mode: terminal` opens the session in a new,
  visible AI terminal in the ticket's checkout instead of the background, through the same
  `POST /terminals` launch the drawer uses. Each of the command's providers is tried in order, as
  for a background session (only the rule's AI tool when one is set). A provider whose tool can
  neither take a first prompt at launch (`[launch] prompt_args`) nor be messaged
  (`[session_push]`) is skipped. The ticket is claimed by that terminal's session worker
  (`<tool>-<terminal id>`), so closing the terminal releases the claim. A ticket another worker
  holds opens nothing (`ticket_claimed`). A terminal that fails to open releases its claim, and
  the next provider is tried.
- **Terminal prompt.** The prompt goes on the tool's command line when its plugin declares
  `prompt_args`. Otherwise it is pushed once the tool can take messages, on the same readiness
  events that deliver an orchestrator session's role prompt, and only once. A pending prompt is
  kept in memory: if the server restarts before the tool is ready, the prompt is not sent, and the
  terminal's claim is released when the terminal exits. The tab is named "<command title> ·
  <ticket slug>", the run joins the command's run history with its terminal, and open clients
  list the terminal at once (`terminal_ai_connection`). The ticket note says the session started
  "in a new terminal".

## 39.3 Headless and API

- `hotsheet-cli settings set automation_rules '<json>'` writes the list, with the same
  validation. `hotsheet-cli settings get automation_rules` reads it.
- `GET`/`PUT /checkouts/{reference}/automation-rules` read and replace `{"rules":[…]}`
  (OpenAPI `AutomationRules`).
- Settings › Automation in the web client is §39.4. Run on Existing Tickets… is deferred
  to HS2-85N9NY.

## 39.4 Project Settings › Automation (HS2-Q60S9A)

The web client's project settings category **Automation** comes right after Milestones.

- **Rule list.** A framed list. Its first row is the built-in **Group new tickets** rule: a
  switch bound to `auto_group_new_tickets` through `/ticket-creation-settings`, with its storage
  scope chip. It can only be switched on or off, and it is hidden while the Automatic ticket
  grouping feature is off. The project's own rules follow in the order they run. Each is a switch
  (the rule's name, with the hint "When … · Then …") and a "…" menu: **Edit…**, **Move Up**,
  **Move Down**, **Delete…** (confirmed). The switch, moves and Delete write the whole list
  (`PUT /automation-rules`) at once. A refused or failed write keeps the last saved list and shows
  a banner; a failed read offers Retry.
- **New Rule…** sits in the settings heading's action slot ("Rule…" when compact), as New
  Milestone… does, and opens **New Automation Rule**.
- **Edit Automation Rule** (a modal, or a bottom sheet below the app's mobile breakpoint): Name,
  **When a New Ticket Matches** (ticket search; empty means every new ticket), **Then** (_Triage
  with AI_ or _Start an AI Session with a Command_), then either **Instructions** or
  **Command** (the project's saved AI commands) and **Session** (_Background_, the default, or
  _New Terminal_), and **AI Tool** (_Project Default_ or an installed tool). There is no per-rule
  allowed-changes list (HS2-S54KA4 feedback). The footer has **Delete Rule…** (existing rules
  only), **Cancel** and **Save Changes**. The dialog writes only on Save Changes, never while
  typing (HS2-RE1PS6). The client checks the server's limits first, and shows a server refusal in
  the dialog with the fields kept.
- **Ids.** A new rule's id is its name in lowercase letters, digits and `-` plus a four-character
  random suffix, unique in the list and never `group-new-tickets`.
- **Freshness (HS2-PV2F9H).** The list is read when the category opens and when the project is
  activated while it shows. Any change to `automation_rules` or `auto_group_new_tickets`, whether
  made through `PUT /automation-rules`, `PUT /ticket-creation-settings`, the settings registry
  route, or by another process editing `.hotsheet2/settings.json` (the CLI, a pull), is announced
  as one replayable, checkout-scoped `automation_changed` event that carries no values. The
  checkout's settings watch compares the effective values, so a write that changes nothing
  announces nothing. While Automation shows for that project, the client rereads the rules, the
  Group new tickets switch and its storage scope quietly; a reread never replaces a list this
  client is still writing. A stream resync rereads them too.
