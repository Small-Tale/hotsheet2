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
- **Session rules** are stored and validated. Launching their AI session for a matching ticket is
  HS2-DFC0T3.

## 39.3 Headless and API

- `hotsheet-cli settings set automation_rules '<json>'` writes the list, with the same
  validation. `hotsheet-cli settings get automation_rules` reads it.
- `GET`/`PUT /checkouts/{reference}/automation-rules` read and replace `{"rules":[…]}`
  (OpenAPI `AutomationRules`).
- Settings › Automation in the web client is HS2-Q60S9A. Run on Existing Tickets… is deferred
  to HS2-85N9NY.
