# 35. Ticket Groups

Ticket groups let a person gather related tickets under one named, collapsible
container in the list and column views. The requirement and the approved mocks are
on `HS2-3XNTSD`; the project group registry is `HS2-9KZSD4`. This document describes the
shipped behavior; the field format is
in [17-ticket-file-format.md](17-ticket-file-format.md), storage and merge rules in
[02-ticket-storage.md](02-ticket-storage.md), the index and search syntax in
[03-indexing-and-query.md](03-indexing-and-query.md), and the HTTP, CLI, and MCP
surfaces in [04-core-server-cli.md](04-core-server-cli.md).

## 35.1 Model (HS2-PDSHNN, HS2-9KZSD4)

- A ticket has an optional `group` **id**. Tickets are ungrouped by default, and a ticket
  belongs to at most one group. An id is ten uppercase Crockford base32 characters, for
  example `7K3M9P2QXA`.
- **Group registry.** Names belong to the project. The code checkout keeps one committed
  file per group, `.hotsheet2/groups/<id>.json` holding `{ "name": "…" }`, so two clones
  that create groups merge without a conflict. Hot Sheet commits and pushes these files
  itself (§35.7). One project can group tickets from all of
  its sources at once: every Markdown/Git source of a checkout shares the registry, and
  external sources join through HS2-PQ4A2C.
- A group is listed while at least one ticket that is not in Trash names it. A registry
  entry with no members is not a visible group, and neither entries nor ticket values are
  ever deleted automatically.
- Names are trimmed and inner whitespace runs collapse to one space. A name is at most
  120 characters on a single line. Names are unique within a project without regard to
  letter case or whitespace: setting a ticket's group by a name uses the existing group
  with that name and creates one only when none exists, and a rename to another listed
  group's name is refused.
- **Unknown ids.** A ticket can name an id that this project's registry does not name,
  for example a store shared with another project, or a registry not yet pulled. The group
  is listed under the placeholder `Group <id>` (`named: false`) and is never dropped;
  renaming it gives it a name in this project. A ticket write inside a project
  (create, edit, batch, CLI, MCP or HTTP) accepts an id only when the registry names it
  or a ticket of the project already stores it, so such a placeholder can still be
  joined. Any other id is refused (`group_not_found`, HS2-00K0M0) rather than inventing
  an unnamed group: pass a name to create a group. Existing placeholders are found with
  `hotsheet-cli groups` (`named: false`) and `ls --group <id>`, and are named with
  `group rename <id> <name>` or moved with `group merge`.
- **Duplicates.** Two clones can each create a group with the same name, leaving two ids.
  Both are listed and flagged `duplicate` until a merge moves one id's members onto the
  other. A duplicated name is ambiguous: operations that name it need the id.
- **Legacy names.** Before HS2-9KZSD4 the field held the display name. Such a value is
  still read, listed under its own name (`legacy: true`), and matched by name. The
  explicit migration rewrites it to a registry id (§35.2). Renaming a legacy group also
  gives it an id.
- **Stores without a project.** A store or connection addressed without its checkout
  (the default-store and `/stores` routes, `hotsheet-cli -C <store>` from outside a linked
  checkout) has no registry. It lists ids under placeholders, accepts ids only (any id,
  because nothing there can name one), and
  refuses create, rename, and migrate with `group_registry_required`.
- Ticketing stays provider-neutral. `ProviderCapabilities.groups` reports whether a
  source stores groups. Markdown/Git does. GitHub, GitLab, and Jira do when their
  connection turns on `hs-group:<id>` labels (`settings.group_labels`, off by default,
  HS2-PQ4A2C); otherwise they report `false` and reject a group write with an explicit
  unsupported error. A checkout write names an external ticket's group through the same
  project registry, so one name is one group across sources.
  [16-external-sync-interface.md](16-external-sync-interface.md) records the mappings that
  were investigated (HS2-TEN9X5).
- Setting or clearing a group does not change a ticket's `updated_at`, like Up Next and
  priority, so regrouping many tickets does not reorder a list sorted by last update.

## 35.2 Headless use

Every group operation the graphical client offers has a headless path that calls
the same workflow. Inside a code checkout linked to the store the CLI resolves names
through that checkout's registry; elsewhere it takes ids.

| Operation                     | CLI                                                                 | MCP                                                                                                        |
| ----------------------------- | ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| Set or clear a ticket's group | `hotsheet-cli edit <slug> --group <id or name>` / `--clear-group`   | `hotsheet_update` with `group` (an id or name, or `null` to clear)                                         |
| Create a ticket in a group    | `hotsheet-cli new --group <id or name>`                             | `hotsheet_create` with `group`                                                                             |
| List groups with counts       | `hotsheet-cli groups [--json] [--all]`                              | `hotsheet_groups` `action: "list"`, optional `all: true`                                                   |
| Filter tickets by group       | `hotsheet-cli ls --group <id or name>`, `--has-group`, `--no-group` | `hotsheet_query` with `group` or `has_group`                                                               |
| Create a group                | `hotsheet-cli group create <name>`                                  | `hotsheet_groups` with `action: "create"`                                                                  |
| Rename a group                | `hotsheet-cli group rename <id or name> <to>`                       | `hotsheet_groups` with `action: "rename"`                                                                  |
| Ungroup every member          | `hotsheet-cli group ungroup <id or name>`                           | `hotsheet_groups` with `action: "ungroup"`                                                                 |
| Merge groups                  | `hotsheet-cli group merge <from>... <into> [--remove-source]`       | `hotsheet_groups` `action: "merge"`, `into`, either `from` or `groups`, and optional `remove_source: true` |
| Delete groups                 | `hotsheet-cli group delete <id or name>...`                         | `hotsheet_groups` `action: "delete"` and `group` or `groups`                                               |
| Migrate legacy names to ids   | `hotsheet-cli group migrate`                                        | `hotsheet_groups` with `action: "migrate"`                                                                 |

Rename is one registry edit and changes no ticket. Ungroup, merge, and delete update every
member in one atomic write per store. Inside a registered checkout the CLI acts on every Git
store the checkout links, as the HTTP routes do, and refuses before any change while one of
them cannot be opened (`group_sources_unavailable`, HS2-6B0H7P). `--all` (`GET /checkouts/{reference}/groups?all=true`)
also lists the registry's groups with no live member at count 0 (HS2-GXKX1Q); ticket views
list only groups with members. By id, rename, merge, and delete reach such an empty group;
a name always means a group with members. A rename onto the name of any group, empty ones
included, is refused, so the whole list never gains a duplicate. **Delete** unassigns every member, Trash
included, then deletes the group's registry entry (the deletion is committed like any
registry write, §35.7); the tickets stay in their sources. **Merge with
`--remove-source`** (`remove_source: true`) also deletes the source's entry once its members
moved; a plain merge keeps both entries, as when folding duplicates. MCP full lists, source
removal, and delete use the named checkout without a connection override (HS2-7Y4J3E).
For MCP merge or delete, `groups` is a nonempty array of ids or names in
place of the scalar `from` or `group` (HS2-3PYXJ5). Each exact input is used
once, in request order. The first operation failure stops the remaining groups
and keeps the earlier changes. The response is `{"applied": n}` on success
or `{"applied": n, "error": {"group": "...", "message": "..."}}` when a
group fails. The count is successful groups, including any successful operation
that moved no tickets. Malformed arrays and mixed scalar/array selectors are
rejected before writes. Scalar responses keep their original fields.
`crates/hotsheet-mcp/tests/groups.rs` checks the batch contract, route forwarding,
and resulting ticket and registry state in a synthetic checkout.

Renaming to the name of a different listed group is
refused; changing only the casing of a group's own name is allowed.

**Migration (HS2-9KZSD4).** `hotsheet-cli group migrate` (and `POST
/checkouts/{reference}/groups/migrate`) is the explicit format boundary of
[19-format-compatibility.md](19-format-compatibility.md) §19.1: reads never migrate on
their own. It creates one registry entry per distinct legacy name key, reusing an existing
entry with that key, and rewrites every ticket that still stores the name, Trash included,
in one write and one commit per store. A rerun finds nothing and changes nothing. In the app,
Project Settings › Ticket groups offers the same migration while legacy names remain
(§35.5.1, HS2-9MDX5N).

## 35.3 Rendering (HS2-WZ3JGZ, HS2-HV8S4Y)

One shared `TicketGroup` component renders a group in both views: a Kerf
`SunkenPanel` holding a `ListHeader` disclosure (size `m`, wrapping, with a count
and a trailing overflow button) and the group's tickets. Groups are keyed by id (HS2-9KZSD4), so two groups with one name
render separately. The title is the registry name, which keeps the user's casing, a legacy
group's own name, or the `Group <id>` placeholder. The client reads names from `GET
/checkouts/{reference}/groups` when the project loads, after each group operation, and
once more when loaded tickets name an id it has no name for; it never polls.

- **Order.** A group appears where its first ticket would appear in the active
  sort, and its members follow that same sort. Ungrouped tickets keep their places.
- **List view.** The list splits into segments. Each run of ungrouped tickets is
  its own rounded card. Each group sits directly on the workspace, separated from
  its neighbors, and holds its own rounded card of member rows. No list surface is
  drawn behind a group.
- **Column view.** Each column shows only its own members of a group, where the
  group's first ticket in that column sorts, with a per-column count. One group can
  therefore appear in several columns at once.
- **Title alignment.** The group title starts on the left edge of the ticket type
  icons below it, in both views and at every width. The header uses Kerf's
  `ListHeader` `leadingEdge="summary-row"`, which compacts with the ticket rows at
  their own width; the app sets no inset token and has no container query for it
  (HS2-HKXSB1). A browser test measures the alignment from 1440px down to 384px.
- **Long titles.** A title too long for one line wraps, and the header grows to hold
  every line, so no line runs under the first ticket. The count, disclosure arrow,
  and overflow button stay on the title's first line. Kerf's `ListHeader` owns this
  geometry (KF-Z7M45B, shipped in 5.0.0-beta.136). The app adds no sizing or clipping
  of its own and does not truncate the title (HS2-0J112R). A browser test measures it
  in Columns from 1440px to 390px and in List from 1440px to 320px, in both color
  schemes.
- **Collapse.** Collapsing a group hides its tickets and keeps its header and count
  in place. The choice is a per-viewer preference for one project, view, and group,
  stored in the browser under `hotsheet.ticket-groups.collapsed` and keyed by group
  id; it is never sent to the server. In the column view a collapsed group is collapsed in every column.
- **Selection and keyboard.** Arrow keys, range selection, copy, and the reader's
  previous and next follow the rows as drawn, across group boundaries. Arrow keys
  and the reader skip tickets hidden in a collapsed group. A Shift range, by click
  or by Shift+arrow, that spans a collapsed group takes the group's hidden members
  where the group sits, in the list and in each column (HS2-XX6HHA). A
  column header's Select All and ⌘A select them along with every other ticket in
  the column, board, or list (HS2-3SJ5G8): a collapsed group carries its members'
  slugs for that, the selection count and batch actions include them, and the range
  anchor stays on the first drawn row. Collapsing or expanding a group, or opening
  its menu, keeps the selection. The group toggle is a button with `aria-expanded`.
- **Group selection appearance (HS2-CZ3723).** When every member of a list group or
  one column’s group is selected, the frame carries the selection highlight and its
  rows retain `aria-selected`. A collapsed group counts its hidden members. A partly
  selected collapsed group shows a dashed selection border, while an expanded one
  highlights the selected rows. The group's accessible description reports all or
  how many of its members are selected. Kerf `SunkenPanel` and `SummaryRow` own the
  selection paint (KF-G0MCNH).
- **Pagination.** A group shows the members that are loaded. When a later page
  loads another member, it joins the group where the group already sits. A column's
  "N of M loaded" count is unchanged by grouping.
- **Filtered results** keep their grouping: a search shows matching tickets inside
  their group containers.

## 35.4 Changing membership (HS2-TX17CM, HS2-PRXD39)

- **Add to Group.** With one or more tickets selected, the ticket context menu and
  the toolbar's More Actions menu show **Add to Group** (Lucide `group`). Its
  submenu lists **New Group…** first, then the project's existing groups; a duplicated
  name shows its id in parentheses. Choosing
  a group moves every selected ticket into it, replacing any earlier membership.
- **New Group dialog.** A required Group Name field with Cancel and Create Group.
  A name that matches an existing group, compared case-insensitively, shows an
  inline error and disables Create Group. Submitting creates the group in the registry
  (`POST /checkouts/{reference}/groups`) and then assigns its id to every selected ticket
  in one bulk update.
- **Automatic** (HS2-4C32A0, Lucide `sparkles`) follows New Group… in the submenu. It asks
  the project's default AI tool (`ai.defaults`, see
  [05-ai-tool-plugins.md](05-ai-tool-plugins.md)) to choose a group for **each** selected ticket
  on its own (HS2-4H6XJ1): the tickets need not end up together.
  - **Backup AI Providers (HS2-G86TV3).** The request walks the same ordered tools as background
    grouping (HS2-RWA8V6): the default tool, then each installed backup. A failed, interrupted,
    timed-out, or unusable turn moves the same prompt to the next tool in a new private connection.
    All tools share one three-minute budget per request turn, so a slow tool cannot extend the
    wait, and a tool left without time is named in the failure toast. Each turn of a large selection
    starts again from the default tool. Nothing is written until every turn has a usable answer.
  - **Request.** The client opens a private one-shot drive connection
    (`POST /drive/connections` with a `hotsheet-automatic-group-` id). It sends one turn carrying
    the loaded tickets' slugs, titles, and categories and the project's groups as JSON (a selection
    over 40 tickets is asked about in several turns), and asks for JSON only, one assignment per
    ticket: `{"assignments": [{"slug": …, "group_id": "<id>"} | {"slug": …, "new_group": "<name>"}]}`,
    leaving out a ticket that fits no group. Nothing opens. The turn's events never join a
    conversation, and the client closes the connection afterwards. The server's automatic grouping
    of new tickets (§35.8) uses the same reply.
  - **Busy state.** While the AI works, the app's corner status reads "Asking <tool> to choose
    groups…", naming the tool asked at the moment, and Automatic is disabled until the request ends.
  - **Result.** Each assignment is validated on its own, and an unusable one is skipped:
    - an id must name a listed group;
    - a new name must be a valid group name;
    - a new name that matches an existing group joins that group;
    - an assignment for a ticket that was not asked about, or a repeat, is ignored.

    The tickets for each resulting group are applied together, like a menu choice, through the
    ordinary bulk update (after creating the group in the registry for a new name; tickets given the
    same new name share it). It is therefore optimistic and undoable, one undo step per group. A toast
    names each group and its ticket count, and how many tickets fit no group. When no ticket fits,
    nothing is written and the toast says so.

  - **Failures.** Each of these shows a toast saying no group was changed, and nothing is written:
    no available AI tool, a failed or interrupted turn, no answer within three minutes (the turn is
    interrupted), and an answer that is not the expected JSON or has no assignments list. With
    backups configured, the toast appears only after every tool has failed, and it names each tool's
    failure.
  - **Headless path.** No separate command is needed: an agent reads `hotsheet-cli groups --json`
    and runs `hotsheet-cli edit <slug> --group <name>`, which creates the group when the name is new
    (§35.2).
- **Remove from Group** appears when the selection contains a grouped ticket.
- **Drag and drop.** Dragging tickets over a group outlines the whole group; there
  is no insertion line because order follows the sort. Dropping sets the group. In
  the column view, a group takes the drop only when every dragged ticket is already
  in that group's column (HS2-K2QA1J). A drag from another column is a status change:
  the whole column is the target even over one of its groups, and the drop changes
  only the status and keeps each ticket's group. A column's or group's drop
  highlight stays while the pointer moves between its children, such as from a
  group header's label onto its toggle or overflow button, and clears only when
  the pointer leaves it or the tickets drop (HS2-1BBXER). While Verified is merged into
  Completed (Hide Verified column), that column holds both statuses: a verified or completed
  ticket, or a group of them, dropped there is already in its column, so the drop changes only
  its group and never its status, as Move Group to never offers that column (HS2-Z5Y2DS).
- **Leaving a group by dragging.** In the list view, dropping a grouped ticket on
  the list outside every group removes its group. In the column view, dropping it
  in its own column outside every group removes its group; dropping it in another
  column changes only the status and keeps the group.
- **Writes** are ordinary ticket updates: optimistic, rolled back on failure, and
  undoable with the standard Undo shortcut.
- **Sources without group support.** When the selection or the dragged tickets
  include a source whose provider does not report `groups`, the menu entries are
  disabled with the reason and the group does not accept the drop.

## 35.5 Managing a group (HS2-8CDFKR)

Each group header has a trailing **Group Actions** overflow button (Lucide
`ellipsis`, named "_name_ Group Actions") that opens the group menu under itself
(HS2-HKXSB1). It is its own keyboard stop after the header's toggle. The header's
label and arrow collapse or expand the group; the overflow button never does, so it
also opens the menu on a collapsed group without expanding it. Closing a menu it
opened returns focus to the button unless a command moved focus elsewhere. Right-clicking a
group header, or pressing the keyboard's context-menu key on it, opens the same
menu. The menu offers **Select All in Group**, **Rename Group…**, and **Ungroup**.

**Select All in Group** (HS2-EYEGDQ, Lucide `check-check`) selects the tickets that
this one container shows, in drawn order: the whole group in the list view, or only the
column's share of it in the column view, like a column header's Select All. A collapsed
group stays collapsed and its hidden members are selected in place, as a column Select
All takes them (HS2-3GHMPB, HS2-3SJ5G8). A single ticket becomes an ordinary single
selection.

**Selecting from the frame** (HS2-3GHMPB). A primary click on a group's frame selects
that group's members in its container. The frame is the lowered panel and its inset,
outside the ticket rows and the header's toggle and overflow controls; a collapsed group's
frame is its header strip. The modifiers follow row selection:

- **No modifier:** exactly the group's members.
- **Cmd on macOS, Ctrl elsewhere:** if every member is already selected, deselect them;
  otherwise add the rest. Other selections are kept either way.
- **Shift:** extend from the selection anchor through the members, in drawn order with
  collapsed groups' members where they sit.

A plain click on empty list space outside any group still clears the selection. The
keyboard path is the menu's Select All in Group.

**Moving a group between board columns** (HS2-4AYKJK). On the board, a group in a status
column can be dragged by its frame or header onto another status column. All of the
group's members in that column move there and stay grouped, including a collapsed group's
hidden members. The move is one undoable batch status change.
Undo waits for that move's pending reply and restores the members whose status changed.
Redo repeats the move. Both shortcuts act on the active project (HS2-T2NN73).

- A drag that starts on a ticket row is still that ticket's drag.
- Dropping a group on its own column changes nothing.
- A dragged group is never dropped into another group.

The keyboard path is the group menu's **Move Group to** (Lucide `columns-3`). It lists each
other status column, without Verified while it is merged into Completed. It is disabled with
a reason when a member's provider cannot change status. List groups are not draggable.
Reordering and merging groups by drag are out of scope. Selecting changes no ticket, so the item
stays enabled for a source without group support. Rename uses the same dialog as
New Group and enforces unique names; it is a registry edit by id, and it also names a
placeholder group. A group flagged as a duplicate also offers **Merge Duplicate Groups**
(Lucide `merge`), which moves every other group with the same name into this one. These
actions go through the server so they also reach members that the current view has not
loaded. Ticket group headers offer no migration; it runs from Project Settings › Ticket
groups (§35.5.1, HS2-9MDX5N) or headless (§35.2).

The overflow button is Kerf's `ListHeader` `overflowAction` (shipped as
`KF-X2MRCT`), following Kerf's Lists and selection convention: a collapsible
section's own commands open from one trailing overflow button, and the row's
context menu exposes the same commands.

## 35.5.1 Project Settings › Ticket groups (HS2-GXKX1Q)

Project Settings has a **Ticket groups** category (Lucide `folder-kanban`) after Ticket
sources. It lists every group of the project, including empty groups, which ticket views
leave out, sorted by name. A quiet line above the list says so; a quiet line below says
that deleting keeps the tickets and merging moves members. The rows sit in the shared
white settings list with separators that Ticket sources uses (`SettingsItemList`,
HS2-MM4VN2), which is Kerf's grouped `List` as in Settings › Automation: Kerf draws the
card, the separators and the corner clip, and insets a focused row's ring so the card
never cuts its left or right edge (HS2-XAVQH2). Each row is a Kerf `ListItem`: the folder icon, the name, the live ticket count
as a chip after the name (0 for an empty group), and, for a name several groups share, each
group's 7-character short id. The workspace toolbar's **New group** pill, on the project tab
row like "+ Data Source…", opens the New Group dialog for no tickets and creates an empty
group.

Rows select like any desktop list (HS2-BR75V8): a click selects one group, Cmd-click (Ctrl
elsewhere) adds or removes one, and Shift-click selects the range from the last clicked
row; Enter and Space do the same with the keyboard's modifiers. Selected rows show Kerf's
pressed paint. Double-clicking a row views its tickets. Rows have no **…** button
(HS2-CK4088). The selection's commands open from a right-click on a row, from Shift+F10 or
the context-menu key on a focused row, and from the workspace toolbar's **…** ("More
Actions for Selected Groups"; at narrow widths the toolbar overflow's "Show Selected Groups
Actions…"), which is disabled while nothing is selected (HS2-D66S3D). A right-click on an
unselected row first selects just that row; on a selected row it keeps the selection. A
refresh drops groups that no longer exist from the selection. When a delete or merge removes
the row a person was on and focus has nowhere else to go, focus moves to the nearest remaining
row: the next one, else the previous one. With no row left it leaves the work area, so no ring
outlines the whole pane. Focus a person moved to another control stays there. This applies to
every selectable settings list through the shared selection wiring (HS2-S6DZTY).

- **One selected group:** **View tickets**, **Rename…**, **Merge into…** (disabled with a
  reason when there is no other group), and **Delete group…** (danger).
- **Two or more selected groups (HS2-4RBNTY):** **Merge Groups…** and **Delete Groups…**
  (danger). While a merge or delete runs, both wait with a reason.

- **View tickets** leaves Settings for the ticket view with a `group:` chip across All
  Tickets; a shared name filters by id.
- **Rename…** uses the Rename Group dialog of §35.5 with the group's listed name.
- **Merge into…** opens a small dialog: "Move _n_ tickets from **name** into another
  group. The source group will be removed.", a **Destination Group** Select of every
  other non-legacy group (a shared name shows its short id), Cancel, and **Merge groups**.
- **Delete group…** asks first in the shared confirmation: "Delete "_name_"?", with "_n_
  tickets will stay in their sources without a group." (or "No tickets are in this group.").
- **Merge Groups…** opens the same dialog titled "Merge groups" with a **Merge Into** Select
  of the selected groups (a name-stored legacy group can move but cannot receive). The
  chosen group stays; every other selected group's members move into it and those groups
  are removed, one group at a time. The menu entry is disabled when only legacy groups are
  selected.
- **Delete Groups…** asks once ("Delete _n_ groups?", naming them and how many tickets stay
  without a group), then deletes the selected groups one at a time.
- A failure part-way through a batch stops the remaining groups, and the toast says how many
  had already been merged or deleted.

While a merge or delete runs, the merge dialog has closed, every group it changes shows a
busy row, and a non-blocking info banner in the project shell (`ShellBanner` with an
indeterminate Kerf `ProgressRing`) says "Merging _a_ into _b_…", "Merging _n_ groups into
_b_…", "Deleting _name_…", or "Deleting _n_ groups…"; the person can keep
working or leave the page. One operation runs at a time across every project (HS2-1S8MTK):
while it runs, every project's Merge and Delete entries are disabled with a reason ("Wait
for the running group change to finish.", or "Wait for the group change in _project_ to
finish." in another project), and another project's shell shows the same banner naming the
running project ("Deleting _n_ groups in _project_…") with "Group merges and deletes in this
project wait until it finishes." An enabled entry never silently does nothing. Afterwards a toast reports the
result or the failure, and the settings list, the ticket views' group summaries, and the
tickets are read again. The page also rereads when another client changes the registry.

**Legacy group names (HS2-9MDX5N).** While the list includes a legacy group (§35.2), a Kerf
`StateBanner` (info tone, Lucide `folder-sync`) sits above the rows: "“_name_” still uses
a stored name" or "_n_ groups still use stored names", with "Migrating gives each one a
group id, so it can be renamed and merged like any other group. Tickets keep their groups."
Its **Migrate Groups…** pill asks first in the shared confirmation ("Migrate _n_ groups?" or
"Migrate “_name_”?", naming the groups and how many tickets are updated; confirm label
**Migrate Groups**), then runs `POST /checkouts/{reference}/groups/migrate` as a group
change: the legacy rows are busy, the shell banner says "Migrating groups…", and the one
group change at a time rule applies (while any change runs, the pill stays in place,
disabled, and the notice adds the wait reason). A toast reports "Migrated _n_ groups; _m_
tickets updated." The list, the ticket views' group summaries, and the tickets are read
again, and the notice is gone once no legacy group is listed. A failure is toasted and also
kept as an alert line below the notice until the next attempt; because the migration is
idempotent, a rerun finishes what an interrupted one left. There is no app-wide banner.
The server rewrites each source's members in one write and reports no progress while it
runs, so the ring is indeterminate.

**Measured decision (HS2-RVF1FK, December 19, 2026).** On a Mac, using synthetic groups of
500 members, the real `hotsheet-cli group` path in an isolated home took 0.95 s for the
first merge, 0.50 s for the repeat, and 1.1 s for delete. These wall times include CLI
process startup. Given those timings, the maintainer chose to retain the indeterminate
banner and existing batch behavior. A batch processes one selected source group at a time,
stops at the first failure, and reports how many groups finished in the toast. Rerunning
remaining groups is safe because members already moved are no longer in the source group.
The maintainer chose to close the proposed durable job with counted progress and per-source
retry as not worth building.

## 35.6 Search (HS2-44W3TP)

- `group:name` and `group:"name with spaces"` match tickets in that group,
  case-insensitively, through the project's registry names; `group:<id>` matches one id.
- `has:group` matches any grouped ticket, so `NOT has:group` finds ungrouped ones.
- Both combine with `AND`, `OR`, `NOT`, and parentheses like every other filter.
- The search field completes `group:` from the project's group names, and the
  syntax help lists the group filters.
- Saved views resolve `group:` through the checkout's registry on the server too, so
  notification rules match the same tickets.
- Saved views accept the same terms.

## 35.8 Grouping new tickets automatically (HS2-FN018Q)

Project Settings › **Automation** lists it first as the built-in **Group new tickets** rule,
checked by default (HS2-Q60S9A, [39](39-automation-rules.md) §39.4; until then it was
Project Settings › General's _Group new tickets automatically_). It is the shared, committed project
setting `auto_group_new_tickets`; headless, `hotsheet-cli settings set auto_group_new_tickets
false` turns it off, and `GET`/`PUT /checkouts/{reference}/ticket-creation-settings` reads and
writes it.

- **Which tickets.** Every new ungrouped ticket in one of the project's Git stores, however it was
  created: in the app, by the CLI or MCP, by an agent, in another window, or by a clone. The
  server's `auto_group` subscriber treats a server write's `created` event, and an external write
  the watcher reports for a ticket created in the last 10 minutes, as new. A ticket created with
  a group, a trashed or moved ticket, and an older ticket that is merely edited are never offered.
- **One turn per burst.** New tickets are coalesced per store for 3 seconds and described together
  (at most 40 per turn) in one private turn of the project's first available AI tool, so an agent fan-out
  spends one successful turn. When a preferred tool is unavailable or its turn fails, the server
  tries the next configured backup, including after an empty or malformed reply (HS2-RWA8V6).
  The turn is never shown as a conversation;
  all attempts share a three-minute limit.
- **The reply.** The prompt asks for JSON only, one assignment per ticket:
  `{"assignments":[{"slug":…,"group_id":…} | {"slug":…,"new_group":…}]}`, leaving out a ticket
  that fits no group. The rules match Add to Group › Automatic (§35.4): an id must name a listed
  group, a new name must be a valid group name, and a new name that already exists joins that
  group. Each usable assignment is written only if the ticket is still ungrouped, as an ordinary
  group change by the system actor `hotsheet-auto-group`; a new name is created in the registry
  first.
- **Failures.** If every configured tool is unavailable, fails, or times out, or the reply is unusable,
  the server writes nothing for that batch and logs its skipped candidates by slug, with the reason.
  The burst's later batches still get their turns (HS2-V50Q59). After two failed turns in a row,
  the burst's remaining batches are logged as skipped without a turn, so a burst never waits on
  more than two three-minute limits while every tool is down; a successful turn resets the count. A ticket is considered at most once per server run; tickets
  created while no server runs are grouped only if the server sees them within the 10-minute
  window after it starts.
- **Automation rules.** Grouping new tickets is the built-in rule of Project Settings ›
  Automation; a project's other automation rules run on the same new tickets ([39](39-automation-rules.md), HS2-RTPZFT).

## 35.7 Publishing the registry (HS2-9EGWC4)

The registry lives in the code checkout, so Hot Sheet commits and publishes it the way the
ticket store publishes tickets, without disturbing anything else in that checkout. The
milestone registry (`.hotsheet2/milestones/`, [38](38-milestones.md) §38.2, HS2-9PYNCN) is
published by the same machinery and rules, with its own status file; commits of either
registry count as registry-only commits for the push below.

- **Commit.** Every registry write (create, rename, a placeholder's name, migration),
  from the app, the server, the CLI, or MCP, is committed in the checkout. The commit
  holds only the changed `.hotsheet2/groups/*.json` files (`git commit --only`): other
  staged or unstaged changes stay exactly as they were. Messages are shaped like the
  ticket store's autocommits:
  - `Create group Sprint`
  - `Rename group 7K3M9P2QXA to Release train`
  - `Migrate 3 group names to the group registry`

  The server commits in the background and coalesces a burst of writes into one commit,
  such as `Create group Alpha (+2 more)`. The CLI and MCP commit as each write returns.

- **Publish.** When the current branch has a registry-only fast-forward, Hot Sheet pushes
  that commit to its upstream. A branch without an upstream keeps its commits locally.
  When the upstream has advanced or the local branch includes unpublished code or a
  merge, Hot Sheet publishes the pending group entries in a separate fast-forward
  commit based on the upstream tip (HS2-HPP3GV). It uses a temporary index and runs
  the repository's hooks. The publisher leaves the checked-out branch, index and
  worktree in place. It verifies the changed files after the commit hooks and pushes
  the exact inspected commit. Unrelated upstream edits stay in place, and simultaneous
  incompatible edits to the same entry stop publication with the entry id in status.
- **Retry.** A lost remote ref race retries from a freshly fetched tip. A failing
  hook or unreachable remote leaves the local group edit available for the next
  write or sync pass. The checkout remembers the local values that were published so
  a repeat sync can recognize an already applied edit. Projected group publication
  leaves milestone registry publication on its existing branch-based path.
- **Published duplicates (HS2-JV4N4M).** A local registry commit left by an earlier
  attempt stays on the local branch after the group-only commit publishes its change,
  so the branch diverges from its upstream and a `git merge --ff-only` fails. After a
  `synced` publication, every registry write and sync pass checks for this case and,
  under the per-repository Git transaction lock, moves the branch to the upstream with
  `git reset --keep`. Unrelated unstaged and untracked files stay as they were, the
  working tree gets the upstream's files (including upstream code), and the reflog
  records `hotsheet: drop published registry duplicate`. The status stays `synced` and
  its detail ends with the move, for example "dropped 1 published duplicate registry
  commit by moving main from (full SHA) to (full SHA)". The move happens only when all
  of these hold:
  - the branch is checked out (not detached) and tracks an upstream, and no merge,
    rebase, cherry-pick, revert, or bisect is in progress;
  - every local commit since the merge base is a non-merge commit that touches only
    `.hotsheet2/groups/` or `.hotsheet2/milestones/` entry files;
  - each of those commits is already upstream, either by patch (`git cherry`) or
    because every entry it touched has the same content at the upstream tip (the
    publisher can coalesce several local commits into one);
  - nothing is staged (`reset --keep` would unstage it), and no unstaged or untracked
    file is one that the move would change.
- **Kept duplicates.** When a published duplicate is present but a condition fails,
  nothing moves. The detail says that a published duplicate registry commit stays on
  this branch, names the failed condition, and says that `git pull --rebase` drops it.
  A busy or detached checkout waits, as for any commit. A branch ahead only by
  unpublished code has no duplicate and reports nothing. If the branch moves between
  the check and the reset, the state is `failed` and the detail names the
  `git reset --keep` command that restores the branch.
- **Waiting states.** A write never fails because of Git. When the checkout is mid
  merge, rebase, cherry-pick, or revert, or `HEAD` is detached, the write is left
  uncommitted and committed by the next write or sync pass. A checkout that is not a Git
  work tree, or that ignores `.hotsheet2/groups/`, is not committed at all; neither is any
  checkout while `HOTSHEET_NO_AUTOCOMMIT` is set.
- **Concurrent Git work (HS2-NM6E27).** Each registry commit holds the same
  per-repository Git transaction lock as the ticket store's autocommit and sync, so the
  background committer, a sync pass, a CLI or MCP write, and a ticket store inside the
  same repository never commit at once. Hot Sheet's own reads of a checkout (repository
  status, the checkout watcher, code review) run with `GIT_OPTIONAL_LOCKS=0` and never
  take `index.lock`. When another program holds a Git lock (the user's own `git`, an
  editor), the commit is retried with bounded backoff (about 3.5 s) while the lock is
  younger than 60 s. A hook refusal is reported at once with the hook's own message. A
  lock that is still held after the retries is also reported at once, and so is a stale
  lock, which is reported with its age. Hot Sheet never removes a lock. The next write
  or sync pass tries again.
- **Pull.** On the ticket store's sync cadence (every 30 s while the server runs), the
  server fetches the upstream branch of each checkout linked to a hosted store. Entries
  the upstream added or renamed, and that this checkout has not changed since the two
  histories split, are read from a machine-local overlay
  (`.hotsheet2/groups-remote.json`) so groups created in another clone appear without a
  manual pull. The branch and working tree stay in place and the files arrive with the
  user's next pull, unless a published duplicate is dropped as described above. The overlay applies only to its recorded branch and upstream,
  and local edits take precedence. After a successful
  group-only push, later upstream changes to an entry, including deletion, can be
  shown through the overlay while its acknowledged local file remains in place. The
  same pass retries publication for changes a busy state or a failing hook deferred.
- **Deleting an upstream-only group (HS2-2WFGAS).** Delete and Merge into… can target a
  group this checkout knows only from the overlay; it has no entry file yet. The deletion
  is recorded in the machine-local `.hotsheet2/groups-removed.json`, and the group
  disappears at once. A group-only commit can publish that deletion directly from the
  latest upstream history. Deletion records are tied to the branch, upstream and
  exact entry that the user saw. If that entry changes, the deletion stays pending
  and the remote keeps the newer entry. A confirmed deletion removes its pending
  record. Older records without a branch remain held until the user repeats the
  deletion on its intended branch or explicitly names the entry again.
- **Status.** The last attempt is recorded in `.hotsheet2/groups-sync.json` as
  `synced`, `local_only`, `waiting`, `blocked`, or `failed`, with one line of detail; a
  registry Hot Sheet does not publish (no Git, ignored, disabled) has none. `GET /checkouts/{reference}/groups` returns it as `registry_sync`, and so does
  `hotsheet-cli groups --json`. `hotsheet-cli groups` prints a warning for `blocked` and
  `failed`, and the server logs them.
- **Change events (HS2-1CWD0H).** Whenever the recorded state changes (not on a repeat of
  the same state), the server emits one replayable `group_registry_sync` change event per
  checkout registered at that code checkout, with `id` the checkout id and `slug` the new
  state (`none` once there is no status). It comes from whichever step recorded it: the
  background committer about 400 ms after a write, or a sync-loop pass that fails or
  recovers. It carries no detail text or paths.
- **Registry edits (HS2-70JS8B).** A rename and the other registry edits change no ticket,
  so they are announced on their own as a replayable `group_registry_changed` event per
  checkout registered at that code checkout (`id` the checkout id, empty `slug`, no names or
  paths). The server's group routes announce it after each successful create of a new entry,
  rename, merge, ungroup, and migration. Edits from another process (the CLI) and entries a
  pull brings, in `.hotsheet2/groups/` or the `.hotsheet2/groups-remote.json` overlay, are
  announced by the checkout's repository watcher, which compares the registry listing (names,
  sizes, modification times) after filesystem events, or on its Git-status cadence when no
  native watcher runs, and announces only a change. The routes and the watcher share one
  observation of that listing per checkout, so a write through the server is announced once:
  by its route, or by the watcher when it handled the file event first (HS2-D4QM8V). A
  write that lands while a starting watcher primes the observation is still announced by
  its route (HS2-F8SHC8). A
  checkout without a Git repository has no repository watcher, so only edits through the
  server reach its other clients. The web client rereads the group list on this event
  exactly as on `group_registry_sync`.
- **Web client (HS2-VFYSQK).** The web client keeps `registry_sync` from each group-list
  read (on project load, after each group operation, and on a `group_registry_sync` event
  for the shown project; no timer) and shows
  `GroupRegistrySyncBanner`, a warning-toned project shell banner beside the ticket-store
  sync banner, while the state is `blocked` or `failed`. Its title is "Ticket groups are
  not publishing changes"; its detail repeats the server's line (which names the next
  step), says that groups are saved on this computer but other clones do not see new or
  renamed groups until they are published, and for `failed` that Hot Sheet tries again on
  its next sync. It has no dismiss and clears when a later read reports another state; the
  change event triggers that read, so the banner appears and clears without a group
  operation.

**This repository's hooks.** Measured on a loaded maintainer machine, the pre-commit
format check took 64-78 s, a pre-push of `main` needs a main-integration window and is
refused without one, and a pre-push of another branch spent 28 s before refusing without a
reviewed test plan. Both hooks therefore pass a registry-only change on a narrow path:
`pre-commit` runs only the whitespace check when every staged path is a registry entry,
and `pre-push` accepts a ref update that is a fast-forward, contains no merge, and touches
only registry entries. Anything else takes the full gate. A registry push to `main` does
not take the main-integration window; an integrator whose window it overtakes re-runs its
preflight.
