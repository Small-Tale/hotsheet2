# 39. Automation rules

Automation rules let a project process new tickets automatically. Built-in grouping is
one rule ([35](35-ticket-groups.md) §35.8). A project can add more rules that start an AI
session for each matching new ticket, with the rule's own instructions or a saved AI command.
The design is HS2-S54KA4 (Design v1 and the maintainer's decisions of 2026-12-07); the engine
and headless API are HS2-RTPZFT. HS2-V34WMB replaced the original JSON-only triage turn with a
full AI session: a rule may ask for any work, and Hot Sheet does not limit it to a field list.

## 39.1 Rules (HS2-RTPZFT)

A project's rules are the shared, committed project setting `automation_rules`: an ordered list
of at most 20 rules. Each rule has:

| Field     | Meaning                                                                                                                                              |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`      | Unique in the project: 1–64 lowercase letters, digits or `-`. `group-new-tickets` and the built-in rules' ids (§39.5) are reserved.                  |
| `name`    | One line, at most 80 characters. Shown in Settings › Automation and in the notes the rule writes.                                                    |
| `enabled` | On by default.                                                                                                                                       |
| `when`    | A ticket search in the saved-view query language, such as `tag:ux-review` or `type:bug AND NOT has:group`. Empty matches every new ticket.           |
| `action`  | `{"kind":"instructions","instructions":…,"mode":…}` or `{"kind":"session","command_id":…,"mode":…}`; `mode` is `background` (default) or `terminal`. |
| `ai_tool` | Optional. If set, only that installed AI tool is used. Without it, the project's ordered AI tools and their backups are used.                        |

Instructions are at most 4,000 characters. `triage`, the kind's name before HS2-V34WMB, is still
accepted and is stored and returned as `instructions` with a background session, through every
writer, `settings set` and the settings route included (HS2-1G8WY3). A rule list that
breaks any of these limits is refused whole, and nothing is written.
Rules are shared-scope only; a machine-local or global value is refused.

**A UX review intake rule (HS2-R77EVX, HS2-F3WJ5Z).** Search for
`tag:ux-review AND created-by:ux-review`, not `tag:ux-review` alone. An AI that splits an intake
copies its `ux-review` tag and attachments onto the new tickets, and those are new tickets too.
It cannot copy the creator: the intake is created by the `ux-review` actor and each split by the
AI. So the narrower search starts one session per intake instead of one per split.
`tag:ux-review AND attachment:review.json` also works, but only while splits leave the bundle off.

The built-in **Group new tickets** rule is not stored in `automation_rules`. It is the
`auto_group_new_tickets` setting and keeps the behavior described in [35](35-ticket-groups.md)
§35.8. The client lists it first (HS2-Q60S9A). The other built-in rules are not stored there
either; they are §39.5 (HS2-FK6PBA).

## 39.2 Running rules on new tickets

- **Which tickets.** Every new ticket in one of the project's Git stores, using automatic
  grouping's definition of new: a server write's `created` event, or an external write the
  watcher reports for a ticket created in the last 10 minutes. Trashed and moved tickets are
  never offered. A ticket is considered at most once per server run, so a rule's own writes
  never trigger rules again.
- **One burst at a time.** New tickets are coalesced per store for 3 seconds. Each enabled rule
  then runs, in list order, on the new tickets its search matches. The list is the enabled
  built-in rules in their fixed order (§39.5), then the project's own rules (HS2-FK6PBA).
- **Every rule starts an AI session (HS2-V34WMB).** For each matching ticket the rule starts an
  AI session that works the ticket. An `instructions` rule's session receives the
  rule's instructions, then a line naming the rule and the ticket. The session has the AI
  tool's full abilities, including Hot Sheet's tools, so it can do whatever the instructions ask:
  edit fields, split the ticket into new tickets, add notes, or change code. There is no reply
  format or allowed-changes list. A `session` rule's session receives a saved AI command's
  prompt instead (below).
- **Every matching rule runs, one at a time (HS2-EW11CA).** Each enabled rule whose search
  matches a new ticket runs on it, in list order. The next rule's session starts only after the
  previous rule's session is done: a background session's turn ended or failed (HS2-0AK8SE), or a
  terminal session's terminal closed (HS2-8Y3M16). A session that runs longer than 30 minutes, in
  the background or in a terminal, ends the rule's turn in the chain anyway. If the session claimed
  the ticket for its own work and still holds that claim, the remaining rules wait for its
  release like any other claim (below).
  When more than one rule matched, each rule's notes say where it is in the chain ("rule 2 of 3").
  - **Searched again.** When a later rule's turn comes, its search is evaluated again against the
    ticket as it is then, so an earlier rule's change can make it stop matching. Such a rule adds a
    note saying that it no longer matches and started no session.
  - **Ended tickets.** A ticket that has been completed, verified, archived, closed, trashed or
    moved by then ends the chain; the remaining rules do nothing.
  - **Someone else's claim.** If another worker or a person holds the ticket's claim when a rule's
    turn comes, the remaining rules wait for its release, for up to one hour. After that, each
    remaining rule adds a note saying that it started no session and who held the claim. This
    includes a worker who claimed the ticket while a rule session ran, in the background
    (HS2-0AK8SE) or in a terminal (HS2-8Y3M16).
  - **Failures.** A rule that cannot start its session, or whose delivery fails, notes why as
    below, and the chain goes on with the next rule.
  - **Prepared, not started.** With HS2-QZVKDV's claims, prepare-only rules leave the ticket Not
    Started (or Backlog, HS2-GC7T9C) across the whole chain.
  - **No polling.** The chain advances on the ticket's change events (a claim's release), a
    session's end (a background turn's end or a terminal's exit) and a claim lease's expiry, never
    on a polling timer.
  - **Restart.** The waiting rules are kept in memory only. A server restart drops them, and the
    ticket is not offered to the rules again: each store records the tickets it offered in its
    machine-local, gitignored `metrics/local/automation-offered.json`, and a later run skips them.
    An offer is kept for the 10-minute new-ticket window plus two minutes, after which the ticket
    is no longer new (HS2-QX5JWW).
- **Cost.** Each matching ticket gets its own session, so a broad search on a busy project starts
  many sessions. Narrow the search to the tickets the work is for.

### Starting the session (HS2-DFC0T3, HS2-V34WMB)

- **Start.** For each new ticket a rule's search matches, the server starts an AI session through
  the same path as running an AI command on a ticket. A `session` rule uses its saved AI command.
  An `instructions` rule uses an AI command named for the rule; that command is not added to the
  project's commands, so its session joins no command's run history. Both use the project's
  ordered tools with their backups and the same claim fence. When a rule names an AI tool, it
  tries that installed tool alone, even if it is outside the configured default and backup order
  (HS2-FX8FZW). A missing or failed named tool does not fall back. If a saved command's preferred
  tool differs from the rule's tool, the named tool uses its own saved or manifest model and
  effort settings. The command's model and effort apply when its preferred tool is the named tool.
  The session receives the rule's
  instructions or the command's prompt, followed by a line naming the rule and the ticket
  (`$hotsheet` and that line when the command has no prompt). Nothing is created; the matched ticket is the one worked.
- **No work claim in the background (HS2-0AK8SE).** A background rule session never blocks a
  worker. Hot Sheet takes the ticket's claim only to fence the start, so no rule starts on a
  ticket someone already holds. The claim keeps the status and is released before the session's
  turn is sent. While the session runs, a worker's `claim` succeeds at once, and the session's
  edits (a milestone, tags, fields, notes) still land under its own actor, because edits need no
  claim. The session's line says that Hot Sheet holds no claim for it: a change that only
  prepares the ticket needs none and leaves its status alone, and before the ticket's actual
  work the session claims the ticket itself, which starts it, and leaves the work to whoever
  holds it. When the turn ends, whether it succeeded or failed, Hot Sheet releases any claim the
  session's worker still holds on the ticket, so no rule session's claim waits out a lease.
- **No work claim in a terminal (HS2-8Y3M16).** A terminal rule session never blocks a worker
  either, even though a person may work in its terminal. Hot Sheet takes the ticket's claim for
  the terminal's session worker only to fence the start, and releases it before the terminal
  opens. While the terminal is open, a worker's `claim` succeeds at once. The session's line
  matches the background one, except that Hot Sheet releases the session's claim when the
  terminal closes. When the session (or the person in its terminal) starts the ticket's actual
  work, it claims the ticket under the terminal's worker id, which starts it and shows the
  terminal's session as the holder.
- **Prepared, not started (HS2-QZVKDV).** A rule's fence claim keeps the ticket's status, so a
  prepare-only rule (such as one that only picks a milestone) leaves it Not Started, and a
  Backlog match stays Backlog (HS2-GC7T9C). A rule's session, in the background or a terminal,
  starts on a Backlog ticket as on a Not Started one (HS2-7P7ZXK). Manual AI command runs,
  schedules and `claim-next` still start the ticket and keep their own active-status checks.
- **Notes.** A note from `hotsheet-automation` records that the rule started a session, naming
  the AI tool and the command (or "with the rule's instructions"), or that it could not, with the delivery's reason code (no AI tool, the
  ticket already claimed, and so on). Delivery failures after the session started are noted and
  the session's claim, if any, is released, as for a manual AI command run.
- **Only AI commands.** A `session` rule naming a missing command or a program or shell command starts
  nothing and notes why. The dialog's Command list offers only AI commands.
- **New Terminal (HS2-NEHY0F).** A rule saved with `mode: terminal` opens the session in a new,
  visible AI terminal in the ticket's checkout instead of the background, through the same
  `POST /terminals` launch the drawer uses. Each of the command's providers is tried in order, as
  for a background session (only the rule's AI tool when one is set). A provider whose tool can
  neither take a first prompt at launch (`[launch] prompt_args`) nor be messaged
  (`[session_push]`) is skipped. The start is fenced by a claim for that terminal's session
  worker (`<tool>-<terminal id>`), released before the terminal opens (HS2-8Y3M16). A ticket
  another worker holds opens nothing (`ticket_claimed`). A terminal that fails to open lets the
  next provider be tried. Closing the terminal releases any claim its session took (HS2-1VAW1C)
  and ends the rule's turn in the chain.
- **Terminal prompt.** The prompt goes on the tool's command line when its plugin declares
  `prompt_args`. Otherwise it is pushed once the tool can take messages, on the same readiness
  events that deliver an orchestrator session's role prompt, and only once. A pending prompt is
  kept in memory: if the server restarts before the tool is ready, the prompt is not sent, and
  any claim the terminal's session took is released when the terminal exits. The tab is named "<command title> ·
  <ticket slug>" (the rule's name for an `instructions` rule), a saved command's run joins its run
  history with its terminal, and open clients
  list the terminal at once (`terminal_ai_connection`). The ticket note says the session started
  "in a new terminal".

## 39.3 Headless and API

- `hotsheet-cli settings set automation_rules '<json>'` writes the list, with the same
  validation. `hotsheet-cli settings get automation_rules` reads it.
- `GET`/`PUT /checkouts/{reference}/automation-rules` read and replace `{"rules":[…]}`
  (OpenAPI `AutomationRules`).
- The built-in rules (§39.5): `hotsheet-cli settings set automation_built_in_rules '<json>'` and
  `settings get automation_built_in_rules`; `GET /checkouts/{reference}/automation-built-ins` lists
  every built-in with its search, instructions and `enabled`, and `PUT` with `{"enabled":[…]}`
  turns on exactly those (OpenAPI `AutomationBuiltIns`, `AutomationBuiltInsWrite`).
- Settings › Automation in the web client is §39.4. Run on Existing Tickets… is deferred
  to HS2-85N9NY.

## 39.4 Project Settings › Automation (HS2-Q60S9A)

The web client's project settings category **Automation** comes right after Milestones.

- **Rule list.** A Kerf grouped `List` (`presentation="grouped"`) with a separator between rows
  (HS2-ZTCBEY, HS2-5F2DF7). Its first row is the built-in **Group new tickets** rule: a static row
  whose trailing switch is bound to `auto_group_new_tickets` through `/ticket-creation-settings`,
  with its storage scope chip. It can only be switched on or off, it is not selectable, and it is
  hidden while the Automatic ticket grouping feature is off. The built-in rules of §39.5 follow in
  the order they run, then the project's own rules in the order they run. Each rule row shows its
  name, the hint "When … · Then …" (and its cost line, for Investigate right away), and an **On** or
  **Off** badge at the row's end (HS2-549969).
- **Selection and verbs (HS2-549969, HS2-JK2XD0).** Rule rows select like every settings collection:
  click replaces the selection, Cmd (Apple) or Ctrl toggles a row, Shift selects a range.
  Right-click, Shift+F10, the context-menu key, or the workspace toolbar's "…" ("More Actions for
  Selected Rules") opens the selection menu. One own rule offers **Edit…**, **Turn On** or **Turn
  Off** (only the one that applies), and **Delete…** (confirmed); one built-in rule offers
  **Customize…** and Turn On or Turn Off. Several selected rules show **Turn On N Rules** for those
  that are off and **Turn Off N Rules** for those that are on; Edit…, Customize… and Delete… act on
  one rule, so they are disabled. Double-click edits an own rule. Rows have no switch and no "…" of
  their own: a selectable Kerf row cannot hold a Switch (Kerf `KF-78V29D`), so the maintainer chose
  menu verbs for beta (2026-12-31); HS2-K64NXN revisits the switch once Kerf ships it. Turn On /
  Turn Off of built-ins writes `PUT /automation-built-ins` at once; of own rules, the whole list.
- **Order and writes.** The project's rules reorder by dragging a row (a selected row drags the
  whole selection), or by Alt+Shift+ArrowUp/ArrowDown on the focused row (HS2-6ZC49J, Kerf
  `KF-JN5PSE`); built-ins are not dragged and are not drop targets, and Group new tickets stays
  first. Turn On / Turn Off, a reorder and Delete write the whole list (`PUT /automation-rules`) at
  once, one write after another; a drop that changes nothing writes nothing. A refused or failed
  write keeps the last saved list and shows a banner; a failed read offers Retry. Rules deleted
  elsewhere leave the selection.
- **New Rule…** is the workspace toolbar pill ("Rule…" when compact), as New
  Milestone… does, and opens **New Automation Rule**.
- **Edit Automation Rule** (a modal, or a bottom sheet below the app's mobile breakpoint): Name,
  **When a New Ticket Matches** (ticket search; empty means every new ticket), **Then** (_Start
  an AI Session with Instructions_, the default, or _Start an AI Session with a Command_;
  HS2-V34WMB), then either **Instructions** or **Command** (the project's saved AI commands),
  **Session** (_Background_, the default, or _New Terminal_) for both, and **AI Tool** (_Project
  Default_ or an installed tool). There is no allowed-changes list (HS2-S54KA4 feedback,
  HS2-V34WMB). The footer has **Delete Rule…** (existing rules
  only), **Cancel** and **Save Changes**. The dialog writes only on Save Changes, never while
  typing (HS2-RE1PS6). The client checks the server's limits first, and shows a server refusal in
  the dialog with the fields kept. If the rule was deleted elsewhere while the dialog was open (another
  client, the CLI or a pull), Save Changes writes nothing and says so in the dialog, keeping the
  fields: it never adds the rule back under a new id (HS2-QRQ3JJ).
- **Customize… (HS2-FK6PBA).** A built-in's Customize… opens **New Automation Rule** filled with
  the built-in's name, search and instructions, in the background. Nothing is written until Save
  Changes, which adds an ordinary project rule; the built-in keeps its own state, so Turn Off the
  built-in if the copy replaces it.
- **Ids.** A new rule's id is its name in lowercase letters, digits and `-` plus a four-character
  random suffix, unique in the list and never `group-new-tickets` or a built-in rule's id.
- **Freshness (HS2-PV2F9H).** The list is read when the category opens and when the project is
  activated while it shows. Any change to `automation_rules` or `auto_group_new_tickets`, whether
  made through `PUT /automation-rules`, `PUT /ticket-creation-settings`, the settings registry
  route, or by another process editing `.hotsheet2/settings.json` (the CLI, a pull), is announced
  as one replayable, checkout-scoped `automation_changed` event that carries no values. The
  checkout's settings watch compares the effective values, so a write that changes nothing
  announces nothing. `automation_built_in_rules` is announced the same way (HS2-FK6PBA). While
  Automation shows for that project, the client rereads the rules, the built-in rules, the
  Group new tickets switch and its storage scope quietly; a reread never replaces a list this
  client is still writing. A stream resync rereads them too.

## 39.5 Built-in rules (HS2-FK6PBA)

Hot Sheet ships ready-made rules, one per task. Each is **off by default**; a project turns one on
in Settings › Automation (§39.4) or with the shared, committed setting `automation_built_in_rules`,
the list of enabled built-in ids. An unknown or repeated id is refused by every writer, and a
machine-local or global value is refused. Every writer stores the list in run order.

- **Maintained by Hot Sheet.** A built-in's search and instructions come from Hot Sheet
  (`crates/hotsheet-ticketing/src/automation_built_ins.rs`), so a later version can improve them
  without anyone editing a rule. **Customize…** (§39.4) copies one into an editable project rule.
  Headless, copy the text below into `automation_rules`.
- **How they run.** An enabled built-in runs as an `instructions` rule in a background session
  with the project's AI tools in order. The enabled built-ins come first, in the order below, then
  the project's own rules, all through the same chain (§39.2). So a prepare-only built-in leaves
  the ticket Not Started (HS2-QZVKDV), every matching rule runs in turn (HS2-EW11CA), and each ticket
  is offered once, so turning a built-in on never re-runs it on tickets that are no longer new.
- **Notes.** The rule's notes name the built-in's name, as for any rule.

| Id                          | Name                                | Search                                   |
| --------------------------- | ----------------------------------- | ---------------------------------------- |
| `built-in-ux-review-intake` | UX review intake                    | `tag:ux-review AND created-by:ux-review` |
| `built-in-choose-milestone` | Choose a milestone                  | `NOT has:milestone`                      |
| `built-in-choose-priority`  | Choose a priority                   | `priority:default`                       |
| `built-in-check-category`   | Check the category                  | every new ticket                         |
| `built-in-find-related`     | Find duplicates and related tickets | every new ticket                         |
| `built-in-investigate`      | Investigate right away              | `category:investigation`                 |

The maintainer's scope gave UX review intake the search `tag:ux-review`; it uses the narrower
search of §39.1 so an intake's splits never start it again (HS2-R77EVX, HS2-F3WJ5Z). Investigate
right away does the ticket's actual work, so its row says that it costs more than the others.

**Choose a priority** (HS2-7B9CN6) searches `priority:default`, the `priority:` term of
HS2-QZQQAD ([03](03-indexing-and-query.md)): a new ticket has the default priority, so the rule
skips tickets whose priority someone already chose.

Each built-in's instructions, exactly as its session receives them:

- **UX review intake:** This ticket is a UX review intake. Read its review file and every screen
  capture attached to it. Create one new ticket for each finding, using the reviewer's own nouns
  for components, placement, states and viewports, and attach the capture that shows the finding.
  Don't implement anything or change any code. When every finding has a ticket, claim this intake
  ticket and complete it with a note that lists the slugs of the tickets you created.
- **Choose a milestone:** This ticket has no milestone. Read the project's open milestones and
  their goals, and set the one whose goals fit what this ticket asks for. If none fits, use the
  project's catchall milestone (such as Future Work), if it has one. If you're unsure, leave the
  milestone unset and add a note headed FEEDBACK NEEDED that names the two likeliest milestones
  and why. When you set a milestone, add a short note saying why. Change nothing else, and don't
  start the ticket.
- **Choose a priority:** This ticket has the default priority. Read what it asks for and what it
  affects, and pick the priority that fits: highest, high, default, low or lowest. Change the
  priority only when you're confident, and then add a short note explaining the choice. If you're
  not confident, leave it at default and write nothing. Change nothing else, and don't start the
  ticket.
- **Check the category:** Compare this ticket's title and details with the project's ticket
  categories. If its category is clearly wrong (for example, a bug report filed as a feature),
  change it and add a note explaining why. Otherwise leave it as it is and write nothing. Change
  nothing else, and don't start the ticket.
- **Find duplicates and related tickets:** Search the project's open tickets for likely duplicates
  of this ticket and for closely related work. If you find any, add one note that lists them by
  slug, likely duplicates first, each with a one-line reason. If you find none, write nothing.
  Never close, merge or change this ticket or any other ticket, and don't start this one.
- **Investigate right away:** This is an investigation ticket. Claim it, then do the investigation
  it asks for: read the relevant code, documents and tickets, and run what you need to answer its
  question. Write up your findings in a note. File a follow-up ticket for each piece of work you
  recommend and name their slugs in the note, but don't implement them. Complete the ticket when
  the investigation is done, or leave a FEEDBACK NEEDED note and release it if it needs a
  decision.
