# 06. Clients

> **Status: Confirmed** (maintainer, revised 2026-08-26). Sequencing:
> **1) browser web UX → 2) Tauri host → 3) native SwiftUI macOS → 4) native SwiftUI iOS → 5) Android
> (Kotlin/Compose).** **Every client is a pure API consumer — no client embeds the
> core.** The server is always a separate process (local included), which the
> client auto-starts if needed and which outlives it.

The first macOS Tauri host packages the production Kerf client, a local Node
bridge, and the Rust service executables (HS2-5R706Q). It opens the same API
client at a private loopback URL; closing the window stops the bridge and leaves
the independent server running. The [desktop build and signing guide](tauri-desktop.md)
describes the Developer ID distribution path. The Tauri host supports OS
notifications (HS2-ZP869N) and opens external links in the system browser or mail
client (HS2-0A7FWS). The native menu bar and command registry remain planned
(HS2-80VPPW).

## 6.1 Principle: clients are views over the service

Every client is a consumer of the same service API (HTTP + WebSocket + MCP). No
client holds authoritative state and **no client embeds `hotsheet-core`** — they
all talk to a running `hotsheet-server`. Two clients on one project show the same
thing because the server is the single authority.

The versioned [client transport contracts](contracts/README.md) record server
paths, core ticket and compatibility shapes, and the live-change replay envelope.
Client implementations should use the shipped server responses as authority;
the route-only operations in the OpenAPI inventory need fuller DTO definitions
under `HS2-11BVBS`.

The web client keeps a separate undo/redo history per checkout. Inspector field
edits, Up Next toggles, and sidebar drops are individual transactions. Undo changes
only fields that still equal the local operation's after-state, so an interleaved
remote update wins while untouched fields can still be restored; redo uses the same
field-aware rule, and a new edit after undo clears redo. An edit's undo values are the confirmed
values its save replaced, recorded when it saves, so undoing it never restores an older edit to
the same field that failed meanwhile (HS2-SSGSR9). The browser keeps the most recent 30
transactions per open checkout and drops that history when the checkout closes, bounding
retained patches and undo callbacks during long sessions.

Following HS1, Cmd/Ctrl+C and X retain structured selected-ticket data while writing
readable text to the system clipboard. A browser without the async Clipboard API (a remote
device on a plain-HTTP LAN origin) still receives the ticket ids, titles, and loaded content
on its local pasteboard through a synchronous selection copy (HS2-B68KPQ). Cmd/Ctrl+V copies the ticket content and uses
` (Copy)`, ` (Copy 2)`, and so on for case-insensitive title collisions. Every pasted or
cross-project-dropped copy starts in Not Started regardless of its source status while
retaining its source Up Next choice; cut originals
are deleted only after destination creation, note creation, and provider-qualified
attachment copying all succeed. A paste is one history transaction: undo archives every
created copy and restores cut originals, while redo reapplies the complete transfer.
Failed transfers archive partial destination tickets and leave cut originals intact.

Paste and a drop on another project or the duplicate target share one copy workflow
(HS2-3AJS22). Titles are de-duplicated against every destination title through bounded
pages. On one host, each ticket goes through `POST /checkouts/{reference}/ticket-copies`
into the destination's default source with an operation id. The server keeps every note
with its authorship, summary and confidence, plus activity notes, attachments, the
creator and source provenance. It drops dependencies, which would point into the source's
store. Between hosts, the client re-creates each ticket and copies every note with the same
metadata, then its attachments. A missing category becomes `issue`.

The local Open project dialog derives its folder value from the selected checkout. Before
any project is selected it uses the portable current-directory value (`.`), never a
developer-specific clone path. Local and remote project variants retain 16 px
dialog spacing and 8 px field/action clusters. Remote choices use shared multiline ListItem
rows with their native padding and interaction treatment, 4 px connected text/list spacing,
and character-wrapped full checkout paths within a width-constrained scrollable list (HS2-XX5Y2X).
On another device, **Open a project** lists only registered checkout roots that are still
directories on the server (HS2-HFP3HM). A deleted or inaccessible folder disappears from
the picker on its next open; its registration remains available for recovery and other
server operations. If a folder disappears after the list loads, opening it reports the
usual project-open error.

Ticket copy/cut/paste shortcuts run only while the ticket work area owns focus and a
ticket list or board is present. The work area shows one continuous focus outline around
its composer and ticket surface. Pointer interaction outside it releases that ownership,
including non-focusable inspector text; an ordinary non-collapsed text selection, native
or Web Awesome editable control, or open dialog always retains native Cmd/Ctrl+C/X/V.
Dragging an unselected ticket moves only it, while
dragging a selected ticket moves the selection; Queue, Backlog, Archive, and (when shown)
Trash sidebar destinations apply the corresponding status — Trash soft-deletes — and
visibly highlight during dragover. A sidebar view, board column, or new-ticket target
renders that highlight from the drag's current target, so a render mid-drag, such as the
sidebar after a view switch, keeps it; it clears when the drag leaves the target, drops, or
ends (HS2-G8EK08). Every ticket drop highlight, project tabs included, also clears when the
drag ends without `dragend` reaching the document: the dragged row hears its own `dragend`
after a render removes it, and a window blur, pointer press, or Escape after a lost drag
ends it (HS2-43A1Y8). A newly created ticket is inserted into both the active
collection and its project cache before it is selected, so that first selected presentation
can be dragged immediately without a deselect/reselect workaround (HS2-6E9RRS).
Right-clicking either a list or board TicketRow preserves an existing multi-selection
(or selects the clicked ticket when necessary) and opens the shared icon-bearing ticket
menu. Shift+F10 or the context-menu key on a focused list, board or milestone-lane TicketRow
does the same in every engine, including WebKit and the Mac app, which send no keyboard
`contextmenu` event: the menu opens below the row at its leading edge (above it when it does not fit), and Escape returns focus
to the row. Chromium's own keyboard `contextmenu` for the same key never opens a second menu
(HS2-QF2D1F; app-side until Kerf KF-0EKJS5). The same keys open the context menu of a focused
attachment row, chip or Markdown reference, a ticket group header control, a milestone inspector card,
a saved view, a terminal visibility group tab and a terminal dashboard preview tile, below the focused
control at its leading edge with focus returned to it on dismissal (HS2-PR3HXJ). They also open the "…" menu
of a repository status file row from its focused row control, below that control, with Escape returning
focus to it (HS2-JJQNTW). Settings › Commands, App Settings → Projects, Devices and Notifications rows
open their page's selection menu from the same keys instead (HS2-8VAEM7, HS2-622N6C, HS2-6348BN,
HS2-Q10YY2). A saved view's sidebar
row starts inside Kerf's popup viewport padding; its keyboard menu stays anchored to the row and Kerf
shifts it the few pixels rather than flipping it to the row's trailing edge (HS2-7JYX6T, HS2-QN9PAV;
Kerf KF-449TPE). Surfaces that also show a menu button
(attachment rows, group headers, saved views, terminal tiles, and the settings and repository file rows) keep that button as the visible keyboard
route; the keys reach the same menu, so the context-menu route does not depend on the engine. A key in
a text field (an editor, a live terminal) or inside an open menu is left to that field or menu. Project and
drawer tabs, milestone settings cards, repairable note cards, permission rules, orchestration project rows,
AI conversation messages and the Live CI section open their menus from these keys through the same shared
opener, each at its existing keyboard anchor, so every surface has one Chromium echo guard and one text-field
rule; no source outside that opener checks the keys itself (HS2-XT3BA1). Pointer-opened ticket menus retain the raw viewport pointer anchor and delegate
all measured popup flipping and shifting to Web Awesome; the app does not pre-clamp
against an estimated menu size that can vary with ticket state. If a live ticket update
replaces the popup or clears its inline anchor, the open menu restores its original
pointer position. Production handlers cover reader opening, category/status/priority changes, batch
Up Next, add/remove tag, duplication, archive, and confirmed soft deletion. A provider
advertising atomic batch support receives one checkout-scoped request with every
concurrency token validated before any write. Each requested ticket and returned result
uses its source-qualified identity so two linked stores can share a native ticket ID
without one update affecting both rows (HS2-MKR1CZ). Other update-capable providers degrade to
visible, best-effort per-ticket progress in the app-level loading indicator (for example,
`Updating tickets… 1 of 2`), rather than a succession of toasts (HS2-TPF3EB). The indicator
clears after the request sequence, even on failure; successful writes remain applied and each
failed ticket is restored and reported. Every metadata/tag/delete write is provider-capability
gated and carries the freshly read opaque
concurrency token; a stale ticket fails instead of overwriting a collaborator's edit.
The inspector and reader status badge opens a status menu. For git-backed tickets,
Started opens a submenu with all six phases and a No phase choice. Changing a phase
on an already Started ticket preserves its lifecycle status; choosing a phase from
another status moves the ticket to Started. External providers omit the phase submenu.
Every phase row responds to pointer hover and click in WebKit as well as Chromium. The
status menu relies on Kerf's PopupMenu (beta.96, KF-YAHAZK) to keep Web Awesome's submenu
safe triangle from overlaying rows; it no longer ships its own override (HS2-0VXN1A,
HS2-80E3X0).
Pointer-positioned context menus and the inspector/reader status popup retain their opening
anchor through view morphs, including a replaced popup host or cleared inline position.
Reopening a context menu immediately after Escape keeps the new menu open even if the
previous popup's close event finishes afterward.
Dismissal ends the status popup's anchor tracking so later renders do not reopen it.
Menu placement (HS2-52JZA3, HS2-G2CN36): a menu opened from a button anchors to that
button's box through Kerf's `openPopupMenuAt` with `anchorTo: 'opener'` (KF-RBCV74). It opens
below the button whenever it fits there, even when there is more room above, and flips above
the button only when it does not fit below; it never covers the button, and dismissal returns
focus to it. These are the terminal tile's More Actions button, a ticket group header's
overflow button, the selected-ticket actions button, a saved view's menu button, the
repository file menu button, and the attachment row and gallery menu buttons; each menu's
trailing edge lines up with its button's. A right-click, long-press, or keyboard menu opens at
its pointer or focus point. Kerf flips, shifts, and caps every menu from its measured size, so
the app estimates no menu size.
In the inspector and reader, Add tag is a distinct button that opens its own anchored,
viewport-contained popover with a Kerf Combobox. It snapshots unused tag suggestions when
opened; the suggestion listbox rises above the popover instead of clipping inside it.
Suggestions are the project's existing tags plus a `development-strategy:<name>` override tag
for every built-in strategy and every custom strategy in the open project's own policy, even
when no ticket carries it yet. The policy is read once per project server when a ticket is
first selected there; another project's custom names never appear, and tags the ticket
already has are not offered (HS2-PN74AH).
Enter, comma, or choosing a suggestion can add repeated tags. Escape restores focus to the
trigger, and read-only providers omit the action entirely. Kerf owns the field, label, and
hint geometry; a List sets the title-to-field rhythm (HS2-4Y6SM9, HS2-C32ERK).
The complete selection remains one field-aware Undo transaction. A capture-phase,
composed-path-aware outside pointer-down dismisses the menu reliably across native and
Web Awesome shadow-DOM controls (including an ordinary click on another ticket row),
while interactions inside the menu remain open; Escape also dismisses it. A
single completed selection also exposes Verified and Not Working. The latter accepts
notes and/or attachments and submits them through one provider-neutral operation that
atomically records one attributed timeline activity before the user's regular note,
publishes all evidence, and returns the ticket to Not Started + Up Next. The activity
subsumes the implied status transition rather than adding a second status event and
carries a concise single-line summary. The actor comes from the store's git `user.name`; when no name is configured,
the timeline uses an unattributed `Reported as not working` label. The explicit
`not_working_report` capability hides the action for
providers that cannot guarantee all-or-nothing behavior; the client never emulates it
with uploads, patches, or compensating deletes. A single Verified or Archive ticket
instead exposes **Reopen Ticket** when its provider supports updates. Reopening is one
undoable update that returns the ticket to Not Started and places it in Up Next; its
terminal lifecycle timestamps are cleared by the service. A selection of two or more Verified or
Archive tickets offers **Reopen Tickets** in the shared right-click and selected More Actions menu
(HS2-BWVD81). The existing bulk operation applies Not Started and Up Next together and records
the previous status and Up Next value of each updated row in one Undo action. If any selected row
is missing or has changed to an ineligible status, the queued action refuses the selection.
The source-qualified identity keeps similarly numbered tickets in different stores distinct when
applying the results.
Providers without update or Up Next support disable the action. The standalone Up Next command
requires all selected tickets to be Not Started or Started. Changing between Queue, Backlog,
Archive, Trash, or ticket-error views clears
the complete ticket selection and its editing state; changing only the list/column or
other presentation mode preserves that selection.
A Trash view appears directly below Archive while the project has soft-deleted
(`deleted`) tickets, and stays while it is the selected view; Archive holds only archived
tickets and moved tombstones, never Queue-owned Verified tickets. The board projection
enforces that boundary even if a provider returns a mixed-status page. When every selected ticket is in Trash, the ticket menu
offers Restore from Trash, which returns each ticket to the status recorded before it was
deleted (Not Started when that is unknown). Restore attempts every selected ticket.
If a batch has failures, the report gives the totals restored and failed and names
the first refusal. Failed tickets remain in Trash and can be retried (HS2-0WD9AQ).
Persistent app errors appear above the collapsed Terminal Drawer control when it is present, so the
error can be read and the drawer opened at the same time (HS2-WHXBFE).
The Trash header also offers Empty Trash when
the checkout has a git-backed ticket source. Its confirmation states the number of tickets
that will be permanently removed from the active store and that git history retains the
files. Confirming closes the dialog immediately, projects an empty Trash, and returns to a
loading Queue while the request runs; success reconciles that Queue and removes the now-empty
Trash destination, while failure restores Trash and presents a persistent server error. When
an external provider keeps some tickets (its connection may not permanently delete them, or
it could not be reached), the workspace returns to Trash and the toast names up to three
kept tickets and counts the rest, with each distinct reason. Like every toast, it stays up
for its reading time and can be dismissed sooner (GH-5, HS2-DBKM89, HS2-PC7VRA). The
header action keeps its icon and label on one line at every supported size.
The server
purges Trash tickets after the project's shared retention period (30 days by default);
git history still holds every purged file. `hotsheet-cli restore` and
`hotsheet-cli purge-trash` provide the same recovery and cleanup headlessly (HS2-MWDR19).

This is the clean client/service split the rewrite is chartered to create, made
**absolute**: the server is a standalone process even for local use, so the client
is only ever a view. Sharp contrast with HS1, where the server rendered HTML via a
custom JSX runtime, the client re-derived logic in a hand-rolled `kerfjs` SPA, and
the Tauri app _owned_ a Node sidecar that died with it.

## 6.2 One access model: talk to a server (local or remote)

There is **one** way a client gets data — over the API to a server. "Local" vs.
"remote" is only _which_ server:

|             | **Local project**                                                        | **Remote project**                 |
| ----------- | ------------------------------------------------------------------------ | ---------------------------------- |
| Server      | A **localhost** `hotsheet-server` (the local bridge starts it as needed) | A server on another device/machine |
| Transport   | HTTP/WS on loopback (+ secret; mTLS optional)                            | HTTP/WS over **mTLS**              |
| Who runs it | This machine's one shared server instance                                | That device's server               |

A client can show local and remote projects side by side (tabs); each tab carries
its server's `(origin, secret)` — carried from HS1's multi-server remote-client
design (§112). A local tab's origin is simply `https?://127.0.0.1:<port>`. There is
no `dataDir`/embedded-core tab kind any more.

**Auto-start and independence.** The packaged macOS app starts its local Node
bridge at launch. When a request first needs the local machine server, such as a
checkout listing, local project open, or browser-auth request, the bridge discovers
it via `${HOTSHEET_HOME:-~/.hotsheet2}/instances/` or **starts it detached** and waits
for it to be ready. The Rust server **keeps running after the client quits** so
in-flight AI work and terminals survive. See
[04-core-server-cli.md](04-core-server-cli.md) §4.3.1 for the service lifecycle.

**Opening before ticket setup.** A valid project folder opens even when it has no sibling
`.hs2` store and no configured external source. The local bridge uses a machine-local
bootstrap store only to reach the standalone server; that store is never linked to the
project. Once the empty checkout is visible, the client asks whether to create and link a
standalone `<project>.hs2` git repository or configure another provider in Sources. The
prompt can be dismissed and returns on a later open until a source is configured.
After a project opens, its generated checkout worklist refreshes in the background from
indexed Up Next tickets. If a Git checkout removes one indexed ticket before that refresh
reads it, the refresh skips that ticket and keeps the remaining entries; other ticket
read errors still fail the refresh (HS2-KJ9WSC).
Global operation failures use a high-contrast alert toast with a keyboard-accessible
Dismiss error action. Dismissing clears only the presented client error; it does not
retry, undo, or otherwise mutate the failed operation, and the rest of the project stays
available for a deliberate retry.
When that folder contains an HS1 PGLite marker, the ordinary empty-source prompt is
replaced by a one-time import prompt that identifies the exact detected `.hotsheet`
source folder, database path, and PostgreSQL version, then asks only for the destination
ticket repository. Choosing Not now is persisted for that checkout and detected source,
so the modal does not return on every launch; a non-blocking project banner retains the
source path and an Import action. A changed source identity may prompt again.
After a successful import and remote backup, a non-blocking project banner offers explicit
cleanup of the old live HS1 data or source-scoped persistent dismissal. Cleanup is
allowlist-only, preserves backups, snapshots, the HS2 store link, and unknown files, and
refuses to delete anything while a registered HS1 channel process for that checkout can
still recreate it. Current registry entries carry the project-derived channel identity;
live entries that explicitly identify another project do not block cleanup, while matching
and identity-less legacy entries remain conservatively blocking.

**Launch screen (HS2-EXADES).** The application document paints a launch screen inside
`#app` before any script or stylesheet loads: the app icon, "Hot Sheet", a progress bar
and a status line. It reads "Loading Hot Sheet…" while the bundle downloads. Once the bundle
runs, it follows the host's real server start phases (HS2-BMZV1D), because the first
session or project request can block until a fresh launch's server has started: "Finding
the Hot Sheet server…", "Starting the Hot Sheet server…", "Waiting for another window to
start the server…" (our launch lost the store lock to a server another window or the CLI is
starting), and "Connecting to the Hot Sheet server…" (registered, not yet answering
`/health`). The bridge's `superviseServer` reports each phase to one tracker
(`clients/web/src/server-start-status.ts`), and the page reads it from
`GET /__hotsheet/server-start?after=<revision>&wait_ms=` by genuine long polling. The route
answers at once for a stale cursor and otherwise when the phase changes or the wait ends;
nothing polls on a fixed interval, and the page aborts its poll once the application mounts
or fails. A phase shows only after it has lasted 300 ms, so a warm restart stays on
"Loading Hot Sheet…" without flicker. A phase that lasts 10 s also shows how long it has
lasted ("Waiting for Hot Sheet to finish starting… 1 min 5 s"), redrawn each second
while it shows; that timer makes no request, and it ends when the phase changes or the
screen is replaced (HS2-EVNG66). In remote browser mode the route answers without the
session check, because that check asks the machine server and would itself wait for the
whole start; it returns only the revision and phase (HS2-EVNG66). Concurrent bridge
requests share one supervision per store, so a start launches at most one server and
reports one phase sequence (HS2-EVNG66). Before supervision, concurrent first requests
for the same machine bootstrap anchor share its initialization through the CLI child’s
exit, even when the metadata marker appears early. A failed initialization is reported
to every waiting request, and the next request can initiate a fresh check. An existing
metadata-only anchor remains valid (HS2-2XFAK9). The Vite development host routes server
start phases to the bridge too. Reload and the failure detail stay hidden through every
phase until the boot guard's failure phase shows them, whatever button rules the bundle's
stylesheets bring (HS2-EVNG66).
A host without the route falls back to "Starting the Hot Sheet server…". A transient
transport failure retries the same revision with bounded backoff while preserving the
last shown phase (HS2-ZE8NHK). If the retries run out, the generic phase appears.
Mounting or aborting ends any pending retry. The first mount into
`#app`, the application or the pairing screen, replaces it. Its phases live in
`clients/web/src/launch-screen.ts`; its rules ship inline in `index.html` because no
stylesheet has loaded when it first paints.

**Boot failure (HS2-C10P75).** A start that fails before the application's first render
never leaves a blank or stuck window. Before the bundle runs, an inline guard in
`index.html` watches for an entry module that cannot load and for an uncaught error or
rejection while the module graph evaluates; it turns the launch screen into its failure
phase: "Hot Sheet could not load. Choose Reload to try again.", the cause in monospace,
and a Reload button (static markup, since nothing from the bundle can render). Once the
entry runs, `clients/web/src/boot-failure.tsx` releases that guard and takes over: a
rejected remote-session check, desktop storage hydration or application start, or an
uncaught error or rejection while the launch screen is still shown, replaces `#app` with
the `BootFailureScreen` (Hot Sheet Could Not Start, Reload as the primary action, the
cause behind Technical Details) and logs the cause to the console. An early failure does
not stop the start: if the application or the pairing screen still mounts, its first
render replaces the failure screen. Browser gates wait for the start screen through
`clients/web/tests/start-screen.ts`, which fails a stuck boot with its launch phase, page
errors, console errors and unfinished or failed requests, so the failed attempt's
`error-context.md` names the cause.

**Remote browser pairing (HS2-7DBJMS).** When the browser host explicitly selects
remote auth, the shipped app asks for a device name before it loads any project.
It displays a short-lived request id and the server's durable id for the owner to
verify on the host Mac. The random challenge remains in page memory; a reload
starts another request. A malformed pairing response leaves Request Access
available and shows its request error (HS2-Y38B9H). After the owner approves through the local CLI, Continue
redeems it into a host-only HttpOnly session cookie. The server and browser
bridge enforce the device's read-only or read-write role; local-only bridge
routes, including desktop storage, stay unavailable. The screen is responsive
from desktop to phone widths. The project picker that follows successful
authentication retains its one-host project picker.

**Desktop remote projects (HS2-BT4KN6).** The desktop `+` control asks whether
to open a local folder or a project already known to another Hot Sheet server.
The latter never invokes the local folder picker. The user enters an explicit
HTTP or HTTPS address, with an optional port (`https://host.example.ts.net` means
port 443), sees the host's approval request, then chooses from freshly discovered
checkouts. Optional CA and client certificate/key PEM paths are read by the trusted
Node host; without a CA, HTTPS needs a publicly trusted certificate (HS2-H4REBS). A
pairing bundle can be selected through Import Pairing Bundle (HS2-P8N4H0). The
host's file chooser keeps the file on the host. Its suggested address is editable,
and the form shows the server ID the host verifies before connecting. A
peer behind Tailscale Serve is reached through its host's peer gateway
([08](08-distributed-and-remote.md) §8.2.1); private session and write proof remain
in the machine secret store. Selected `(server, checkout)` pairs persist in the
machine registry, not browser storage. Tabs include the server label and use
composite ids so identical checkout ids on different hosts remain independent.
The desktop bridge routes REST and change WebSockets to each tab's reviewed
server; removing or reviewing one binding closes only its sessions. The phone
browser continues to list projects from its single connected host. The dialog's
form scrolls in Kerf's native dialog body, so a focused field keeps its whole focus
ring at every width (HS2-MV0BA4). Approved servers are list rows with the server name
above its origin. Long origins wrap at narrow widths (HS2-28EC8R). Selecting a row opens
discovery, and Edit and Remove sit in its overflow menu. The chosen server's projects are list rows under a "Projects on <server>"
heading, and unavailable ones are disabled with their state. The optional TLS paths sit
in a closed Advanced TLS Settings disclosure (HS2-A5CKQS).
**Remote terminals (HS2-PPHJMZ, HS2-JJKVJJ).** A remote tab's terminal drawer
attaches to that server's PTYs: the bridge upgrades `/terminals/{id}/attach` on the
reviewed server with that server's private session, Origin and CSRF proof (and its
CA and client certificate), and closes the stream when the binding is removed or
changes. A launch runs in the remote checkout's own directory: the bridge reads that
checkout's root once from the remote `GET /checkouts/{id}` and substitutes it for
the composite id the drawer sends, refusing another tab's id. A server lists all
of its terminals, so the bridge shows a tab only the terminals whose launch
directory (else reported directory) lies in its checkout, choosing the most
specific open checkout on that server, and presents their launch directory as the
tab's composite id for the client's ownership rule. Two tabs on one server, and
equal checkout ids on two servers, therefore never share a terminal. Creating,
typing into or attaching a remote terminal needs the host owner's **read-write**
approval of the desktop's session ([08](08-distributed-and-remote.md) §8.2.3);
the read-only drawer explanation is tracked by HS2-NHB2XF.
**Remote AI connections (HS2-TCJQHX).** Creating an AI chat or Drive connection
through a remote tab translates that tab's composite checkout id to the native id
only inside the trusted bridge. The bridge scopes host-wide live connections and
saved tool sessions to the owning open checkout, then presents their project as
the composite tab id. A tab never receives a sibling checkout's connections; two
hosts exposing the same native checkout id remain separate by reviewed binding.
Connections registered against a linked ticket store follow that tab's store
membership, even when two tabs share that store. A different descendant directory
is not a connection owner. Peer tabs from an older binding revision or a changed
server identity do not participate in ownership. Write operations still require
the remote host's read-write approval.
**Remote AI prompts (HS2-HSFVHC).** A remote tab answers its AI prompts exactly as a
local tab does: a Claude `AskUserQuestion` card (and **Answer in terminal**) posts
`POST /terminals/{id}/question/answer` through the tab's project API to the hosting
server, whose hook poll receives the answer; a permission answer posts
`POST /permissions/{id}` the same way. A host lists every pending permission request
it holds, named by its own checkout identity (`checkout:<host checkout id>`), which the
browser cannot match to a composite tab id. The bridge therefore relabels each request
whose checkout, root, or linked store belongs to an open remote tab on the same reviewed
binding with that tab's id, so only that tab shows it. A request no open tab owns passes
through unchanged, as a local request does.
On a remote-mode host the `/__hotsheet/remotes` routes are host-only: a session
with the **local** grant manages the registry like the host's own browser, and
any other session gets 404 and is never offered Remote Project (HS2-HBM3JN). The
dialog shows the host's JSON error or a readable message for its status. It never
shows a raw parser error for a reply that is not JSON. The same session opens a
paired server's projects there: `/__hotsheet/project-api/remote:*`, the remote members
of the channel mux and their channel WebSockets need the local grant, because a
cross-server tab rides the host owner's peer credentials. Any other session gets 404,
a closed virtual socket or a refused upgrade (HS2-F04J42).

**Remote project open (HS2-3HC9HT).** A remote browser opens projects through
`POST /__hotsheet/remote/projects/open` rather than the local
`/__hotsheet/projects/open`, which stays off the remote allowlist. The remote
route takes only a root or checkout id. It opens a checkout only when the host
server already lists it, using that checkout's own linked store, and it skips
the project setup refresh that writes into the host repository. An unregistered
root answers 403. The client uses this route, and the open-projects picker in
place of the folder chooser, whenever it counts as a remote client: on a page
stamped with the remote auth mode, unless its paired session carries the
**local** grant (HS2-85W6BE), whatever hostname reached it; otherwise when
loaded from a non-loopback origin. A local session opens projects by path and
uses the folder chooser like the host's own browser. The same device reads Hot Sheet 1
migration status through `GET /__hotsheet/remote/projects/migration-jobs`, which also
answers only for registered checkouts (HS2-9FWETT); starting a migration, removing
HS1 data, and creating a Git ticket store remain host-only.

On a remote device, Hot Sheet explains and disables the controls that start or retry
a Hot Sheet 1 import, connect or retry a backup, remove old files, or repair the old
registration (HS2-14RX3G). Existing migration details and reconnecting to the job
status remain available. Git ticket repository setup and its **Connect & push**
action also require host access. The client checks host access before sending these
mutations, and the remote bridge exposes only the existing read-only status route.

**Host-only actions on remote clients (HS2-F78B1S).** Some actions launch a process or
native dialog on the machine running the server: the configured `git difftool` (ticket
commits/Code Review, repository status ranges and worktree files), attachment and
repository-file Open/Reveal, corrupt-ticket Reveal, and the native folder chooser
(project path, HS1 ticket store, git ticket-store location, conversation export
destination and saved-conversation open). A remote client (as defined under Remote project
open above, or `?device=remote`) refuses these before any request with the explanation "… on the
computer running Hot Sheet, so it isn't available from this device." Code Review shows it
as a toast because its inline message can sit below a long commit list; other surfaces use
their existing error display. Open Project keeps its remote checkout picker, and an
attachment's host **Path** stays available because terminals run on that machine. The
inventory is in HS2-E0HC6J. Since HS2-TYS5SS those controls also render disabled up
front, with the same explanation as their tooltip (or the menu item's disabled reason):
the components take a `hostActionsAvailable` prop that defaults to
`hostActionsAvailableHere()` (`clients/web/src/host-only-actions.ts`), and the click-time
refusal stays as a backstop. Browser-native replacements (in-page diff, attachment
preview/download, server directory browser) are separate design work.

Linking a Git ticket repository by path and changing a Git source's location are
host-only too, because the server refuses them to a session without host access
(HS2-S8R3PD). Ticket source setup disables the Git repository create and link choices
on a remote device. The Git source editor disables **Location**, its unverified-recovery
checkbox and **Save location**, with the explanation as the field hint and the button
tooltip. The source's color, ticket prefix, Remove and provider sources stay available.
Repository compaction's execute form works the same way on a remote device (HS2-9H01J2).
Its New Mirror Backup Path field, its Exact Confirmation field and **Back Up and Rewrite
History** are disabled, with the explanation as the backup field's hint and the button's
tooltip. The read-only preview and the plan stay available.
A `host_access_required` refusal that still arrives for any host-only action shows the
same explanation (HS2-CGXGWY).

On the host, **Link an existing Hot Sheet 2 git ticket repository** opens a folder
picker for a local checkout of the repository. When either Create choice finds a
Hot Sheet 2 store at its destination, the app offers **Link Repository** and
shows that path before linking. Cancel leaves the project and the existing
repository alone. The confirmed link uses checkout source admission, as does
`hotsheet-cli checkout add-source`, and preserves the existing repository's remote.
Newly created repositories still open the backup and push step (HS2-7VB81E).

## 6.3 Web client and Tauri desktop host

- **Durable controlled desktop close.** Before closing a native window or quitting,
  capture local recovery and await every pending desktop preference/draft-string
  revision, including large Unicode values above the browser keepalive budget
  (HS2-E0H7S0). Preserve the window/bridge until the current request succeeds;
  coalesce repeated requests and reject stale or foreign acknowledgements.
  Capture/write failures or the bounded deadline leave the app open with a retry
  notice. Capture the latest editor value with its qualified destination and edit-start
  merge base even when an older server save is held; failure to create this local copy
  must prevent success acknowledgement. A durable recovery copy does not require a
  successful ordinary server save. Crash and force-termination guarantees remain outside this contract.

- **Window chrome follows the app theme.** A pinned App Settings → General → Theme
  (HS2-EFTHS6) sets the main window's native theme, so the macOS title bar and
  traffic-light area match the document; Auto releases it to follow the system
  (HS2-15W35F). The same choice sets both PWA `theme-color` metas to the pinned
  scheme's color and restores their per-media colors under Auto. The choice applies
  at startup and live on change; details are in `docs/ui-design-philosophy.md`.

- **Web first.** Build and iterate on the Kerf web client in a normal browser before
  adding its Tauri host. A `/ux-demo` route renders the real production components
  against deterministic mock service adapters for isolated and composed UX review. Its
  shell uses `@kerfjs/ui`'s `Catalog` and `wireCatalog`, with URL-addressable selection,
  native responsive navigation/relationships/theme controls, focus-preserving desktop
  selection reveal, Kerf-native component bounds/margin inspection, app-owned review
  tools, and a machine-readable Hot Sheet component metadata extension alongside Kerf's.
  Keep the platform-neutral component responsibilities close to the planned macOS
  SwiftUI architecture; share concepts and API contracts, not rendering primitives.

- **Approved remote projects over mTLS (HS2-W6JHT1).** The packaged macOS app
  opens and restores an approved remote project through its local bridge. The
  bridge uses the reviewed peer identity, client certificate, and approved
  session for upstream ticket reads and the WebSocket change stream. A peer
  ticket change refreshes the open project. Follow the
  [packaged Mac proxy checklist](manual-test-plan.md#packaged-mac-proxy-to-an-mtls-peer-hs2-w6jht1)
  for the isolated acceptance exercised with the native webview.

- **Worker view (HS2-T7EVFD, HS2-E9SR7R).** The Workers
  segment sits beside List and Columns in the project workspace. Show one column per
  observed worker, with a card naming the worker, tool or kind, observed availability,
  and a quiet detail such as last seen or the background parent. Keep the integrator
  in the first column. A supported, registered background agent gets an adjacent
  column that names its parent; the dispatcher has its own explicit identity when
  present. Do not infer either role or availability from another worker's activity.
  For each source whose current worker snapshot confirms a shared AI Work Focus,
  show the selected milestones and the excluded Up Next count (HS2-6HP49D). The
  setting is edited in Project Settings → Milestones; the banner follows source
  events, disappears when cleared and suppresses stale observations on failure.
  Within a worker column, distinguish offered reservations, live claims under
  **Working on**, and ordered tentative **Planned next** tickets. The integrator
  column shows **Integrating** work for its own source from the current pool, even
  after the original worker releases the ticket claim (HS2-A482J0). **Waiting to
  integrate** and **Remote CI** remain distinct. If a source has no live integrator,
  its former worker retains active integration under **Unresolved**. Handed-off
  work does not make the former worker appear busy. Preserve a disconnected
  worker's column and label its retained work **Unresolved**, without
  a live spinner. A worker column lists each source-qualified ticket once even
  when the read model carries several operations or a live claim for it: the most
  advanced record chooses the section (integrating, remote CI, handoff or verifying,
  live claim, accepted, offered, done, expired claim, then a review-returned blocked
  operation), and a tie keeps the later assignment (HS2-8SZBJJ). The same ticket
  still appears under each other worker that holds it. Render a ticket card only
  when its authoritative, source-qualified details say **Started**, or when
  a closed code handoff still awaits default-branch or CI evidence (HS2-59B0Z3).
  A live former worker shows that work under **Waiting to integrate** or **Remote CI**.
  Once the record settles, the card and section counts update while the selected
  inspector and unsaved edit remain available (HS2-D5KXBA). Keep the worker header and
  its empty state when a live worker has no listed work. Missing details do not prove a
  ticket is Started. A card completed while the Workers view is visible leaves
  through the shared ticket motion: it fades out in place while the column closes
  up, and reduced motion removes it directly (HS2-PM42ZM).
  If a source or tool cannot be observed, say that coverage is
  unknown rather than showing zero workers. Keep idle live workers visible and give a
  genuine zero-worker state. The default retains no recent-only columns after a session
  stops. A disconnected worker stays while it has an unresolved assignment, claim,
  plan, code handoff or integration gate. A former worker that left the pool reads
  as disconnected; it is an **Unresolved claim holder** only while it still holds a
  live ticket claim (HS2-ESFNC1). The server checks original and recorded
  rewritten commits against the locally observed remote default branch. A closed
  or parked handoff remains visible while that evidence is pending.
  The historical worker view, Git refs and coordination records are preserved.
  While the server reports past workers (expired sessions holding no work,
  HS2-V9BXWF), the status strip above the columns ends with an **N Past** toggle
  (HS2-CPBSG9). Pressing it asks every Workers long poll for `include_past=true`,
  restarting the stream without a cursor, and shows each past worker as a normal
  column with a muted **Past** badge in place of its availability and a
  **Last seen** time (its session lease expiry). Pressing it again hides them at
  once. The choice belongs to the current project for this session; the toggle
  is absent while the count is zero, and an otherwise empty view says
  "No current workers for this project."
  Each worker card shows where the worker works (HS2-F27PB6): one full-width plain
  control with the Lucide `git-branch` icon reading `<branch> · <worktree folder>`
  (branch first, so a narrow card ellipsizes the folder), or **Detached at
  <short SHA>**, **Worktree missing** (`folder-x`) or **Location unknown**
  (`map-pin-off`). The location comes from `coordination register`, which records the
  checkout root of its working directory automatically (`Session.checkout`; a
  same-generation renewal without a report keeps it). The server shows it only after
  validating, through plain Git file reads, that it is the project's own checkout or a
  linked worktree whose common directory is the pool's and whose back-link in
  `<common>/worktrees/<name>/gitdir` names it; any other report reads **Location
  unknown** and its path never leaves the server. Paths are shown relative to the
  project checkout, never absolute. A session that reported nothing shows no control.
  The control opens **<worker> Git Status**, a Kerf `DialogSurface` (full screen on a
  phone) reading `GET /checkouts/{reference}/workers/{worker}/git-status?connection_id=`.
  The request names a worker, never a path; the route revalidates and then shows the
  branch, worktree path, upstream and ahead/behind, the default branch (`origin/HEAD`,
  else the project checkout's branch) with ahead/behind counts, and the working-tree
  changes (first 500). It is inspection only: Refresh and Close are its controls. It
  re-reads when its source's worker view is pushed, and closes when the project or the
  Workers stream changes. Missing and unverified locations explain why nothing is read.
  Coverage lists each uncovered ticket source once, by name, merging the server's
  `coverage_gaps`, the project's non-Git sources and failed worker-view loads by
  connection id (HS2-7WE7CQ). A failed read or failed load is a warning banner,
  **Workers Not Shown for Some Sources**, naming each source with its problem. A source
  failure also removes that source's last worker snapshot from visible columns; it
  cannot leave a stale **Available** card beside the warning. A recovered snapshot
  clears the warning even when its replay cursor has not changed (HS2-KX87JC). A source
  that cannot support coordination by design, one this pool does not watch, unloaded
  ticket sources, and unknown live connection status sit in a collapsed **Workers not
  shown for N sources** disclosure, one plain line each. Both say tickets are
  unaffected; neither claims a worker is missing. An older server without
  `coverage_gaps` falls back to `uncovered_sources`, so coverage never reads as
  complete when it is not. Ticket activation opens the existing inspector; this
  monitoring view adds no launch, stop, or message actions.
  **GitHub Up Next** (HS2-53Q87P) shows a read-only preview after choosing a linked GitHub
  source. It reads up to 40 open issues with the provider's `up-next` label, marks
  a truncated result, and distinguishes empty results from unavailable or disconnected data.
  Existing source-qualified change events and cursor recovery refresh the preview while
  it is selected. A verified GitHub delivery is needed for live provider updates.
  The Workers coverage warning still describes the coverage of worker and claim information.
  The integrator card adds an outline badge naming the session's recorded
  integration strategy (for example **Serial integration**) when the server reports
  one; older servers omit it (HS2-NEY1QH). The policy itself is edited headlessly
  or through `PUT /checkouts/{id}/integration-strategies`; Project Settings → Development
  workflow allows a selection's required mode with a confirmed reason (HS2-N0KNHK) and edits
  the whole policy in its Integration policy section (HS2-NJZ495, HS2-SVD5WA).
  Under a configured Steady Main goal, the Workers view also shows the source's
  last green main promotion, next target, and current staging action (HS2-0BJ1A3).
  The target is an escalation cue: a red or unverified staged SHA never promotes.
  Policy and batch events use the existing worker-view cursor; target time comparison
  does not issue fixed-interval requests. Older servers omit the cadence summary.
  When the effective ci-staged strategy has a release train (docs/34, HS2-RCKZSE), a
  **Release Train** block beside it shows the departure state (Departure open since a
  local time, Next departure at a local time, or Departs only on command), the green
  staged tip's short SHA, the pending ticket slugs, why an open departure waits (Red
  staged tip needs correction, Staging CI in progress, or No staged work yet) and the
  last train id (HS2-15VJSS). While no departure is open it offers **Depart Now…**,
  which asks in the app's confirmation dialog, naming the tickets the train carries,
  and then calls `POST /checkouts/{id}/release-train/depart` for that source. The
  route records a commanded departure like `coordination train-depart`, answers an
  already open departure unchanged, answers 409 without a train, and publishes the
  strategy change event, so the Workers long poll shows the open departure. A
  failure is a toast. The next scheduled departure is compared with the local clock;
  nothing polls.
  Once a source has a batch ledger, the Workers status region shows a warning banner
  while its circuit breaker is tripped (when, why, and that integration falls back to
  one ticket at a time) and one banner per unfinished batch with its state, member
  slugs, CI run, attributed follow-ups, and abort reason (HS2-S76HW1). The worker view
  and MCP `hotsheet_workers` carry the same `batches` member; older servers omit it,
  and a malformed member hides only the banners.
  A worker card that states ticket preferences adds outline chips for each filter,
  strict filters first (`only: glance`, `avoid: T2`, `prefer: bug`), a line for its
  pending request (`Requested HS2-…`) or the authority's refusal with its reason and
  detail, and, for a live idle worker whose strict filters match nothing, its
  `Idle: …` reason. Older servers and workers that state none show none of these
  (HS2-6WFCZR; real-app visual review is HS2-3PXPP7).
  The Workers status region shows a warning banner for each source reporting
  `starving_tickets` (HS2-JXQJKR). It names the source and lists each ticket slug
  and elapsed unmatched duration from the authority's report. When a matching idle
  worker registers, or the ticket leaves the ready queue, the banner updates or
  clears by the same live tickets channel. Servers omitting the new field remain
  compatible. A failed source read hides that source's stale starvation facts.
  The notification rule editor offers the **Starving Ticket** event.
  Use the shared column ticket summary and Kerf's column track: horizontally
  reachable columns on desktop and paged columns with a next-column peek on phones.
  Preserve column identity, order, focus, and scroll across updates and size changes.
  **Sort (HS2-YCYXQ3).** The workspace sort control, in the toolbar and the narrow
  overflow menu, is enabled on Workers and orders the tickets inside each worker group
  by Recently Updated, Priority, or Title, toggling direction like List and Columns.
  Column order and group order stay fixed. Workers, like Columns, offers no Status sort,
  since every worker-column ticket is Started. **Planned next** keeps its plan order: it
  is the tentative dispatch order, and a re-sort would misstate what dispatch takes next.
  A ticket whose details are not loaded keeps its place after the sorted ones. Workers
  remembers its own sort (default Recently Updated, newest first) beside List's and
  Columns', and re-sorting re-renders the loaded columns without a refetch.
  **Selection actions (HS2-HJC6ZW).** With a Workers ticket selected, the toolbar's
  Up Next star and More (…) actions, and the star in the narrow overflow menu, act
  on that ticket as they do in List and Columns. The star shows and toggles its Up
  Next state. More opens the same selected-ticket menu, with no worker launch, stop,
  or message entries. Both are disabled with no selection, and an unsupported source
  keeps its disabled reason. The selection resolves by source-qualified id, so a
  slug shared across sources acts only on the selected ticket. A change keeps the
  selection and re-reads that ticket's details.
  **Search (HS2-N7T4HV).** The workspace ticket search, with the same field, syntax,
  and help as List and Columns, is enabled on Workers in the toolbar and the overflow
  menu. Its query filters the tickets inside each worker group and updates each group's
  count; a group left empty disappears. Every worker column and card stays visible: a
  column whose tickets all fail to match shows a quiet **No matching tickets**, distinct
  from an idle worker's **No assigned or planned tickets**. The search reads Started
  tickets in every collection (all pages), whatever sidebar view is selected, and a
  selected shared view's query does not apply in Workers; it matches tickets only, not
  worker names. A ticket whose details are not loaded cannot match a field query, so a
  search hides it. While a refined query waits for its answer the columns keep the
  previous matches; clearing the search restores every ticket. The query is the one
  workspace search: switching between List, Columns, and Workers keeps it and runs it
  again for the new view's scope. Workers offers no All Tickets switch, and its
  Started-only results do not drive the sidebar's per-view search counts.
  HS2-DBECD0 owns the authoritative worker/coverage read model, HS2-XCMAVT owns
  tentative plans, HS2-E9SR7R owns the screen and phone composition, and
  HS2-1Z3T0Z owns lifecycle and rendered verification. The approved synthetic
  design captures are attached to HS2-T7EVFD. The client reads each linked Git
  source through the authenticated cursor endpoint and reports unsupported or
  unavailable source coverage. Accepted cursor-driven ticket details also reconcile
  the exact source-qualified selected inspector, preserving focused drafts and their
  edit-start merge bases (HS2-J118P3). Detail reads wait for local saves; reads made
  stale by a save or a newer ordinary source refresh retry before publishing, without
  requiring another worker cursor. Responses from a previous project or selection
  cannot replace the current inspector. Wider lifecycle validation remains HS2-1Z3T0Z.

- **Responsive mobile layout.** The web client has a desktop size floor (the app-shell
  `min-width`, 1024px). At and above it the two side panels — the left project sidebar and
  the right ticket inspector — sit beside the main column and resize/persist as usual. Below
  it the client switches to a single-column mobile layout: the app-shell drops its min-width,
  the project sidebar becomes an absolute overlay that slides in over the main column, and the
  work area becomes a **phone navigation stack** (HS2-AZTESX) in place of the right rail and the
  ticket reader modal. The overlay starts closed, and tapping away, pressing Escape, or its own
  Hide control dismisses it — standard mobile-drawer behavior.

  The phone navigation stack is Kerf's Workbench `compactNavigation` (KF-CD05D5, wired by
  `wireWorkbench`): the workspace (list, board, or page) is its root view and everything the
  desktop shows in the right rail or the reader is pushed over it, with Kerf's Back control in
  each pushed view's toolbar naming the view it returns to. A plain row tap resets the stack to
  the list plus that ticket's reader, which shows the row-backed partial until the detail loads;
  range and toggle multi-select taps never push, and bulk actions stay in the toolbar. The
  pushed ticket is the reader itself (its frame, drafts, and routing are the desktop reader's)
  without Minimize or Close. Double-click, Return, Open ticket, Respond to Feedback, deep links,
  new tickets, and restoring a reader minimized on a desktop push it too. A ticket link inside a
  pushed ticket pushes another view at any depth; a ticket from another project shows that
  project's name under the ticket number. Back keeps the row selected and the list's scroll
  position and returns focus to the originating row; drafts are flushed on Back, as closing the
  reader flushes them. Workspace row stars stay above their own row content and behind the moving
  reader throughout the push and pop (HS2-68QAKM). Every pushed view also adds a same-URL browser
  history entry, so the browser's Back, Android's Back, and the iOS edge swipe pop the stack;
  Forward into a closed view and a reload settle on the restored stack (`src/phone-navigation.ts`,
  `src/phone-navigation-history.ts`). Escape steps back when no editor, menu, or dialog owns it.
  Back's own history step is tracked like any other, so a layout switch that empties the stack
  before it lands never sends the browser past the app's first entry (HS2-T2FJBX).
  The workspace search shortcut returns to the root and focuses search after the open
  readers finish saving. A failed save keeps its reader open (HS2-CSP42A).
  Crossing the breakpoint preserves focus and selection in a feedback response, including
  a response at a character position. A nested
  dialog stays above the remounted reader, and closing a linked reader returns focus to the
  original link in its parent (HS2-XBWGP6, HS2-NXSMC7, HS2-15PE59, HS2-AZTESX).
  An orchestration card, the Orchestration settings project, a Systems machine, and an
  unreadable ticket push their right-rail details the same way; the empty notification
  inspector, the unavailable-project placeholder, the Workspace Grid ticket rail, and Stats
  details are not shown on phones. The terminal drawer stays docked under the stack at every
  depth; pushing a terminal as its own full-screen view from a ticket's live-claim control is
  HS2-AZTESX follow-up work. Crossing the breakpoint back
  to desktop restores the side-by-side layout from the persisted desktop preferences, which
  the ephemeral mobile-open state never changes. A crossing in either direction changes the rails at
  once, without the collapse slide, as Kerf's own responsive overlays skip it for presentation
  changes; the person's own Hide and Show keep the slide (`src/breakpoint-rail-motion.ts`,
  HS2-WKFVZ7, HS2-HA9RRG). The breakpoint is applied from JavaScript (a
  `data-mobile` attribute) so the layout switch and the overlay behavior stay in sync
  (HS2-ZK51WP). AppShell is Kerf's `Workbench` (HS2-P289N2): the sidebar is its left rail, the
  inspector or ticket rail its right rail, and the terminal drawer its bottom drawer, and the
  mobile switch is each rail's `presentation` (`overlay` below the breakpoint, with the
  Workbench's responsive breakpoints turned off, because Kerf's `responsiveOverlayAt` only
  knows its 704px/448px container breakpoints) rather than reimplemented overlay geometry; the
  Workbench owns the panels' collapse motion, separators, resize handles, width cap, shadow,
  inert collapsed content, and restore corner, and `wireWorkbench` drives and persists the
  rails' sizes. Each rail's Workbench `collapsed` signal is the one overlay state, and
  `wireWorkbench` drives it (HS2-Y1B1Y1): overlays are exclusive, an open overlay takes focus
  and keeps Tab and Shift+Tab inside it, wrapping at either end, including macOS WebKit's plain
  Tab, which skips buttons without Full Keyboard Access (`KF-ZYWBMY`, HS2-VRBQB2), Escape or a press outside closes it, and focus returns to the control
  that opened it. A menu or dialog the overlay launches (a context menu, a popup menu, a
  confirmation dialog) renders outside the panel, so each rail passes Kerf's `keepOpenOn` the
  `isSidePanelPortal` policy (`src/mobile-layout.ts`): a press inside such a surface does not count
  as an outside press, and the panel stays open beneath it (HS2-5APX20, `KF-5D6T81`). Kerf's Workbench overlays carry no backdrop, so the shell keeps a passive
  backdrop that dims the column and keeps the tap from reaching the control beneath it; Kerf
  reads that tap as the outside press. The left rail's surfaces (project sidebar, settings and
  notification navigators, terminal operations) expose panel parts — a toolbar, the standard
  collapse `toggle`, content, footer, and Pane configuration — that the Workbench composes
  (HS2-RWGQWN): the toggle carries `aria-controls`/`aria-expanded` and names the panel it
  shows ("Show project sidebar", "Show notification sidebar"), and the Workbench relocates it
  to the leading edge of the workspace toolbar while the rail is collapsed, so the shell
  composes no Show/Hide sidebar controls of its own. The right rail works the same way
  (HS2-QQW6CT): every right-rail surface — the ticket inspector, its loading skeleton, the
  empty/multi-selection placeholder, the notification inspector, the unreadable-ticket recovery
  surface, and the workspace grid's ticket rail — exposes panel parts with one standard toggle
  (`toggle-ticket-inspector`, "Hide/Show ticket inspector", "… notification inspector", or
  "… ticket rail"). The panel toolbar carries the ticket number and actions (the ticket rail: its
  project selector), the panel's fixed `header` keeps the inspector's title, live-claim notice,
  needs-review and confidence notices, close outcome, duplicates, a title (or other header-only)
  field conflict, and section tabs pinned while the one Pane content scrolls, and the Workbench relocates the toggle to the
  trailing edge of the workspace toolbar while the rail is collapsed; Kerf's Pane pads the
  header and content slots for the device safe areas. The workspace grid's ticket rail is a
  Workbench navigation panel (HS2-FY06N4, Kerf `KF-WW33YJ`): a controlled NavStack whose root view
  lists tickets and whose pushed view is the selected ticket's detail, each with one toolbar row
  (the detail: Kerf's back control, the ticket number, the ticket actions, then the rail toggle)
  above its pinned header and scrolling content; `wireNavStack` animates push and pop and moves
  focus into the new view. The
  reader modal is not a Workbench panel: it renders the same parts through `SidebarPane` with
  its own close and text-size controls instead of the rail toggle.
  Reopening a recently viewed ticket renders immediately, without the loading skeleton
  (HS2-4Q04Z9): `clients/web/src/ticket-detail-cache.ts` keeps a bounded (50-entry, LRU,
  project-scoped) cache of full ticket details, and selection presents the cached detail at
  once — overlaid with the live list row's summary fields when the row's `updated_at` shows it
  is stale — then refreshes it in the background with one detail read (no polling). A newer
  revision replaces the shown ticket; an edit already begun keeps its draft. A background read
  that one of this client's saves to that ticket overlapped (a save was in flight when it was
  sent, or began before it was answered) may carry the copy from before the save, so it is
  neither shown nor cached: the read is repeated once the saves settle, at most four times in
  all (`clients/web/src/local-ticket-writes.ts`, HS2-DX9X13). A ticket with no
  cached detail renders from its list row while the detail loads (HS2-15833W): the inspector's
  `contentLoading` partial variant shows the row's title, status, priority, category, tags,
  blocked reason, and notices at once, with Skeleton placeholders for details, notes, the
  timeline, code review, and attachments; the partial surface is inert and `aria-busy` (its
  reader and Up Next actions disabled) until the detail read presents the full ticket. The
  value-free loading skeleton remains only for a selection whose list row is not available
  (and for the terminal rail's pushed detail, which pushes once the detail is loaded).
  The shell and viewport roots clip offscreen panels without becoming scroll containers: opening,
  clearing, and typing in search must not pan the whole workspace, including across desktop/mobile
  resize. Embedded AI conversations also opt into flex shrink containment so their header,
  transcript, and composer remain inside the mobile center column (HS2-KTW27J). The workspace and
  inspector keep independent scrolling, and
  overlay controls remain accessible (HS2-JBTPNR). The production root uses the dynamic viewport height rather than
  iOS Safari's larger layout viewport. Mobile project and inspector overlays paint through the
  full dynamic viewport—including over an open terminal drawer—instead of inheriting Kerf's generic
  85vh popover cap. Their white surfaces extend into device safe areas while padding interactive
  content away from the top, side, and bottom insets (HS2-3BVWME). Every scroll owner that
  reaches a screen edge still reaches it: the inset is padding _inside_ the scroller (with
  matching scroll padding), so content scrolls under the status bar or home indicator while
  its last item can be scrolled clear. The project sidebar is a Kerf `Pane` that does this
  itself (header, scrolling content, footer) for the edges it lists; the ticket inspector's
  pinned header carries the top inset and its scroller the bottom one; the mobile main column's
  top toolbar claims the top and inline edges, and the list workspace and each board column
  scroller carry the bottom inset whenever the terminal drawer is collapsed (an expanded drawer
  owns that edge). The inset phone workspace combines that safe-area padding with
  Workbench’s measured restore-corner clearance. Its last row and group actions can
  scroll above the collapsed drawer control, even when the list otherwise just fits.
  When two floating controls are present, the scroller clears the larger overlap
  (HS2-FW9CJT, HS2-4J6764). The PWA declares the `black-translucent` status-bar style (HS2-KWBEC7): under
  `default` (tried in HS2-7W39YD), installed iOS 26+ web apps still draw under the status bar but
  report a zero top inset and a viewport one status bar short, which hid the whole top toolbar
  behind the status bar. Every top-edge surface pads by `env(safe-area-inset-top)` through the
  safe-area tokens, and the decorative server-busy strip and its label hang from that inset
  rather than the screen edge, so nothing the app paints sits blurred under the status bar; the app's physical safe-area tokens feed Kerf's logical `--kui-safe-area-*` tokens
  so both share one override point (HS2-4A29RR). The terminal-drawer restore and workspace-grid zoom controls
  use Kerf `FloatingToolbar` with dark `ToolbarControlGroup` controls, adding the device safe-area
  insets so they remain above the browser's bottom chrome and home indicator as those appear or
  retract (HS2-43N9ZB, HS2-W3GPHW). The expanded phone terminal drawer owns the bottom edge: Kerf's
  Workbench pads the drawer's panel content by the home-indicator inset, so a single terminal, a
  one-row (horizontally scrolling) grid, and a vertically scrolling grid all stop above the unsafe
  area; the app grows the drawer's resize minimum by that resolved inset (228px usable plus the
  inset) and keeps the grid zoom control at the padded edge instead of adding the inset again
  (HS2-ZEC4QV). On mobile the
  Columns view remains available (HS2-ZYJMDP, replacing the earlier list-only rule from
  HS2-1XCHZT): the edge-to-edge board uses TicketBoard's `paged` layout, showing one
  near-full-width column at a time with the next column peeking in. The workspace-grid ticket
  rail offers the same paged Columns view beside List and Notifications (never Settings), built
  from the rail's own filtered and sorted tickets without column continuations, snapping to the
  nearest column and pushing into the rail inspector on selection like the list (HS2-656Q43). Kerf
  `ColumnTrack` scrolls the board columns horizontally and, when a swipe, drag, or wheel scroll is released, snaps with an animated
  scroll to the nearest column start (native CSS mandatory scroll snapping; instant under
  reduced motion). Crossing the breakpoint keeps the view-mode preference and switches between
  the paged and side-by-side grid layouts, restarting at the leading column. Because there is no persistent
  side inspector on mobile, a plain tap on a ticket in the list pushes its reader onto the phone
  navigation stack (range/toggle multi-select taps and the terminal ticket rail are excluded);
  Back returns to the list, and the selection persists so tapping pushes it again (HS2-N7RPFP,
  HS2-AZTESX).
  The phone reader's content scrolls beneath the collapsed terminal drawer's floating restore
  control, and its last actions, and anything focused or scrolled into view, rest above it: the
  reader's Pane opts into the block-end scroll clearance published by the Workbench restore corner
  (KF-9ZG865, HS2-7D85SD, HS2-X0XS0F).
  A hidden inspector (side rail or overlay) opens on its own only to show one ticket's
  details: selecting a whole column or group selects its tickets and leaves it hidden
  (HS2-85TR7P).
  Creating a ticket likewise pushes the new ticket's reader with its details editor focused,
  as on desktop, instead of leaving the editor inert offscreen (HS2-QFW2A7, HS2-AZTESX). The editor
  takes focus only after the closing composer has returned focus to its launcher, so a busy main
  thread cannot let that restore blur and close the editor (HS2-8YHY6V). The
  left/right sidebar keyboard shortcuts use the same mutually exclusive mobile overlays without
  changing the persisted desktop sidebar preferences (HS2-KN79XP). Crossing from desktop into mobile closes the desktop panels;
  reopening the inspector positions it fully within the viewport, including at 940px.
  Resize checks measure the settled open overlay, since a closing panel remains in the
  DOM during its exit animation (HS2-5JKNGS). The horizontal project tab strip
  and the page-header view title also do not fit a narrow column, so on
  mobile the project tabs are replaced with a project Select (the dashboard mode switcher and
  Add-project action remain) and the view title is replaced with a view Select that switches ticket
  views — both reusing the workspace-grid rail's Select controls and wiring (HS2-4C5RM7). The view
  Select mirrors the sidebar's views: Trash while it holds tickets or is open, custom views, and
  Ticket errors while diagnostics found corrupt tickets or that view is open, and it always names
  the visible view (HS2-0VPMFS). A workspace search filters the selected view without renaming
  it: the page heading keeps the selected view's title while search text or tokens are active
  (HS2-18Y67S). To compact
  the mobile toolbar (HS2-0SARDD): the redundant project name is dropped from the main toolbar (the
  project Select already carries it), both the project and view Selects are borderless and sized to
  their selected label rather than stretching, and while search is open the view-mode segmented
  control is hidden so the search field gets the full toolbar row.
  Open-search keyboard intent dismisses the compact inspector overlay before focusing workspace
  search, so the field is reachable rather than merely focused behind a panel (HS2-CSP42A).
  It preserves an existing query and desktop panel preferences, and remains suppressed while
  a modal dialog is open.
  The project combobox has the stable accessible name `Project`, independent of selected project
  text and migration status;
  Kerf owns forwarding that name to the actual Web Awesome shadow control without adding a
  visible label or changing the compact geometry (HS2-Q6EM0B). The name survives project
  changes and switching between desktop tabs and the mobile Select.
  On non-mobile project tabs, the current ticket view, notification view, or settings
  category replaces the redundant project name in the compact main-toolbar title. The
  main toolbar and project strip share one header without a divider between them; the
  content boundary remains below the strip. The same divider-free join applies to the
  compact mobile toolbar and project row (HS2-090AGV). The separate large
  page-header row is omitted, and the ticket-view action moves to the far
  trailing edge of ProjectTabBar. Selecting the already-current project tab while the
  Notifications or Settings view is open returns to the ticket view the user last had
  open, list or columns, remembered in the workspace preferences across reloads; on a ticket view
  that click is a no-op (HS2-42T028, HS2-QZZ4JB). Orchestration projects remember their own view apart
  from the software projects' ticket view, Orchestration by default (HS2-BRRSYM, §26.26). No project
  tab ellipsizes to make room, local or remote: each keeps the width its name and icons need and
  the strip scrolls instead (HS2-MDJCV9, Kerf `nameOverflow="visible"`, superseding HS2-A7QPW4's
  shrink-then-scroll; HS2-08P0V5 for remote `<host> · <project>` names). The strip uses Kerf's
  content allocation (KF-NC70QT, HS2-JS47HP, as the drawer strip does, HS2-RDF0YF), so even a tab
  wider than the whole strip (for example one tab at 1024px with the drawer grid open) keeps its
  whole name with its start revealed, and the strip pans through the rest.
  Add project stays immediately after the last project tab;
  only when the tabs overflow and the strip shrinks and scrolls does it end up beside the
  ticket-view action (HS2-NE8JBS). While the project tabs overflow the strip, the strip first folds
  its Global Dashboards buttons (Workspace Grid, Systems, Cross-Project Stats) into one Global
  Dashboards menu whose choices switch the shell exactly like the buttons, the current one checked; a
  lone Systems button, with both dashboard features off, stays a button (HS2-B0RJBY). If the tabs
  still overflow (for example several projects at 1024px), the far-edge New ticket
  launcher shortens to the terminal rail's compact `Ticket…` label so the tabs fit; it returns to
  `New ticket…` once the strip has room for the full label again, so it never alternates at the
  boundary (HS2-RNR35H); the dashboard buttons return after it, once the strip has room for them
  (HS2-B0RJBY). Tabs scrolled out of view are marked by a divider on each strip edge they hide
  beyond, which follows the scroll position and clears once every tab fits: the strip is Kerf's
  trackless `rail` TabBar, whose overflow dividers `wireScrollDividers` drives (HS2-19VRFW).
  An overflowing strip scrolls freely, with no whole-tab snapping: a scroll stays where the user
  leaves it (maintainer, HS2-6CY096, which retires HS2-3PKQM2's snap). Selecting a tab that is
  already wholly in view never scrolls the strip. A clipped tab scrolls only to its nearest edge,
  so it is wholly inside the strip and never jumps to the strip start. An unselected tab can be
  partly cut at either edge, under its divider (KF-729NM1, KF-2WNNHE).
  One project at 1024px with the inspector open keeps the full `New ticket…` label. Settings → Commands' `Add group…` and `Add command…` pills shorten to their
  compact `Group…` and `Command…` form under the same rule, so at medium widths such as 1100px with
  both rails open the project tab keeps its label (HS2-MQPY61). Because project tabs keep their
  full width under content allocation (HS2-MDJCV9, HS2-JS47HP), a lone tab wider than the strip's
  room reports as overflowing and the stages yield to it, selected or not; an exact fit (`endFree` 0)
  is not overflow and yields nothing. A stage returns only once `endFree` exceeds its width by 2px,
  so it never flips at the boundary. The overflow, the launcher's width, and the bar's spare room (`endFree`) come only from
  Kerf's public `wireTabBars` `onFitChange` report, never from TabBar's private parts or the app's own
  measurement (HS2-A2CSNB, HS2-YATB6S). The Workspace Grid and Cross-project Stats strips keep it
  beside the last project tab too, never on the far edge (HS2-YFKQT1). Workspace Grid and Cross-project
  Stats retain their existing main-toolbar titles. Mobile retains its two compact project
  and view rows, including the New ticket action in the view row (HS2-9R1F91).

  A browser that refuses local storage writes can still switch projects and update the
  current workspace and conversations. Later saves can persist the active project,
  workspace preferences, session, and conversation state when storage accepts writes
  again (HS2-XXP9MM).

  Project tabs can be minimized without closing or unregistering their projects (HS2-4Q9DVS).
  Desktop offers Minimize Tab above the close commands in a tab's context menu; the phone
  project row offers Minimize Tab and Close Tab in the actions menu beside the picker, after
  Show Waiting Session while one of the project's AI sessions waits (HS2-7G57F8).
  The context-menu key or Shift+F10 on a focused project, terminal, or AI chat tab opens the
  same context menu a right-click opens, anchored below the tab, with focus on its first
  command; Escape returns focus to the tab (HS2-QEWM8K).
  Minimized Projects appears immediately before Add Project while any project is hidden.
  Its restore menu lists projects in their original tab order, adds a host or path when
  names collide, and restores a chosen project to its original slot and activates it.
  Each restore row shows its project tab's own presentation (HS2-R64JXA): the tab name, the
  cloud for a remote project (a folder for a local one), and the tab's trailing status (Up
  Next badge with its active-ticket ring, attention, disconnected, notification, and
  migration indicators), drawn by the same shared helpers as the tab; the ring fills and
  centers on its badge in the menu as on the tab (HS2-AB46NG). The menu keeps Kerf's
  default popup inset (HS2-7DWS3S).
  Hiding the selected tab activates the next visible tab, then the previous one; hiding a
  background tab leaves the workspace alone. When all tabs are hidden, Workspace Grid or
  a neutral workspace still exposes restore and add controls. Bulk close commands act on
  visible tabs only. Minimization is an identity-keyed client display preference across
  reloads; terminal sessions, project configuration, CLI access, and permission prompts
  continue while their project tab is hidden.

- **Installable web identity.** Every web route publishes a web app manifest, the
  exported Hot Sheet flame favicon, square installed-app icons at 192 and 512 pixels,
  a maskable 512-pixel icon, and a 180-pixel Apple touch icon. Browser chrome and the
  browser chrome follows the standard surface: `#ffffff` in light mode and `#1c1c1e`
  in dark mode. The manifest uses the light surface as its theme color and retains a
  lowered-surface `#f2f2f7` splash background. It launches at the application root in standalone display mode.
  These static identity assets are bundled into production; Hot Sheet does not use a
  service worker to cache live project/API responses or introduce a second client
  version lifecycle.

- **Stable local development by default.** `npm run dev` in `clients/web` copies the
  package into a snapshot and starts Vite there. Snapshots live in the per-user cache
  directory (`~/Library/Caches/hotsheet-web-stable` on macOS, `$XDG_CACHE_HOME` or
  `~/.cache` on Linux, `%LOCALAPPDATA%` on Windows; `HOTSHEET_WEB_STABLE_TEMP_ROOT`
  overrides it), never the OS temporary directory. macOS's daily `$TMPDIR` sweep deletes
  files not accessed for three days, and cloned snapshot files keep their source's old access
  time, so modules Vite had not read yet (such as a lazily imported entry)
  disappeared from a running snapshot and were served as `index.html` (HS2-ZJ6VN3). Each
  snapshot records its owning process, and startup prunes snapshots whose owner has exited.
  The launcher names the real checkout in `HOTSHEET_REPO_ROOT`, and every bridge lookup of a
  Rust binary resolves through it (`src/repository-root.ts`), never relative to the running
  module or the snapshot's working directory: the migration lock used to resolve
  `hotsheet-migrate` beside the snapshot's parent, so every HS1 import on the stable host
  failed with a spawn ENOENT before the migrator ran (HS2-KFKE8W). A missing migrator now
  reports "Hot Sheet migrator is not built at …" instead of a raw spawn error. The lock
  helper, which lives as long as a running job, runs in the OS temporary directory rather
  than the snapshot. On Windows, a helper that outlived a terminated Vite kept the snapshot
  busy, so the snapshot could not be removed (HS2-TBD9H2). The launcher
  also exits, stopping Vite, when the process that started it dies without signalling it
  (it notices the reparenting with a local check, no network request), and force-kills a
  Vite child that ignores the shutdown signal after five seconds (HS2-4SSWV5), so an
  interrupted test runner or terminal never leaves orphaned dev servers behind. The running app retains the
  development bridge and `/ux-demo`, but concurrent edits in the checkout cannot trigger
  HMR or expose a partially edited multi-file state; restart the command to load a new
  snapshot. Generated package-local `target` and nested native `src-tauri/target` output
  are excluded from the snapshot, like `dist`, test results, and dependency output
  (HS2-R7T9XB). Adjacent native source and unrelated nested source directories named
  `target` remain included. Tests are left out too: the top-level Playwright `tests`
  directory and every sibling `*.test.*` / `*.spec.*` module, which no browser entry or Vite
  config imports. The launcher copies the remaining files a bounded number at a time rather
  than one by one, so a Windows host, which pays tens of milliseconds per new file, prepares
  the snapshot in seconds instead of about a minute (HS2-RSZ3TW). Each stable process also owns a private Vite dependency cache inside its
  snapshot and disables runtime dependency discovery. A later route may therefore load a
  previously unseen ESM dependency without Vite optimizing it and forcing a document
  reload. Instead, at startup it walks the browser import graph from `src/main.tsx` and
  `src/ux-demo/main.tsx` (static, re-exported, and lazy imports; not types, stylesheets, or
  Node modules) and passes every bare package it reaches to `optimizeDeps.include`, so the
  dependencies are pre-bundled once. A new tab then loads a few dependency bundles instead of
  roughly 2,000 raw `node_modules` files, which is about 420 requests instead of 2,400 and matters
  most over a LAN (HS2-N9RD7X). Vite cannot reuse one snapshot's pre-bundle in the next, because its
  config hash includes the snapshot path, so every start used to pre-bundle cold: about 0.2 s on
  macOS, but most of an 89 s start on a Windows x64 runner. Each snapshot therefore seeds its
  private cache from a shared store of verified pre-bundles, `vite-deps` beside the snapshots
  (`HOTSHEET_WEB_STABLE_DEPS_CACHE` overrides it). A store entry is keyed by the Vite version, the
  lockfile, the rest of Vite's config-hash input, and the path from the cache to the installed
  dependencies. A start copies the matching entry into its own cache and stamps its own config
  hash; Vite still checks the lockfile and config hash itself and pre-bundles again on a mismatch.
  Only a cold start whose Vite config hash equals the plugin's replica of it publishes, through a
  temporary copy renamed into place, so concurrent starts never see a partial entry; the store keeps
  the newest three entries. A second `npm run dev` therefore skips the pre-bundle (HS2-H3X4JB). Playwright and Vitest use separate disposable Vite caches, so a test run cannot
  mutate the cache of a maintainer's running stable client. Because a dev server can still
  full-reload for other reasons (a watched file with no HMR boundary changing, a
  self-invalidating module, or a server restart) and a reload wipes the console, a dev-only
  diagnostic records every Vite reload trigger — the event kind and the module path Vite
  blamed — to `sessionStorage` and re-surfaces the most recent one after the page returns, so
  an otherwise unreproducible "the client just refreshed" report captures its own cause. It also
  captures `vite:ws:disconnect`, because a dev-server restart or crash reloads the client on
  websocket reconnect via a direct `location.reload()` that dispatches **no** HMR event (and can
  start a fresh document that clears `sessionStorage`); the last trigger is therefore also mirrored
  to `localStorage`, and a navigation-type `reload` with no session-log trace is surfaced as that
  connection-loss cause — which points at a dev-server restart/crash (for example under memory
  pressure) rather than an HMR update (HS2-8JV12R). The launcher
  passes the original repository root into the snapshot. The bridge resolves native debug
  binaries from that root using `CARGO_TARGET_DIR` or the default `target` directory, and
  explicit binary overrides take precedence (HS2-0XGJ5K). The stable launcher serves no Vite websocket/reconnect
  client (including on the root index route); Vite's transformed CSS modules use a local style-only
  runtime so startup CSS still renders without an HMR connection. A transient dev-server connection
  loss therefore cannot reload the application; reload manually after restarting the snapshot. Use `npm run dev:hot` only
  when actively developing the web UI and immediate
  HMR is desired. Browser tests use `dev:hot` on a separate default port and never reuse
  an already-running maintainer server. Signal handling is active before snapshot creation:
  an interrupt during startup prevents Vite from launching, awaits the in-flight snapshot,
  and removes it before returning the conventional signal exit status. After Vite starts,
  shutdown first waits for the child to exit and then removes the private snapshot before
  the launcher itself exits; every path removes its signal listeners and prevents concurrent
  Vite writes from racing snapshot cleanup. On Windows, the test-owned Vite launcher also
  stops and drains descendants of its exact child PID before removing a disposable cache;
  a native `esbuild.exe` may outlive Vite's parent exit (HS2-XP3Y4D). Stable-dev
  browser checks allow the snapshot copy a bounded 30-second readiness window
  under full-suite I/O load, fail immediately if
  the launcher exits, and include its captured output in timeout and early-exit diagnostics
  (HS2-2D5CXN). Before the lazy terminal-runtime check imports `terminal-viewport-runtime`
  in the browser, it waits on the module graph's readiness. It fetches that module and every
  same-origin module it statically imports, including the pre-bundled `@xterm` deps, until each
  answers 2xx. A browser import that still fails reports the failed requests and the launcher
  output, not only "Failed to fetch dynamically imported module" (HS2-SJDJ7E).

- **Startup delivery budget.** Vite development intentionally serves the source module
  graph as separate requests: a cold local profile on 2026-09-03 loaded 175 scripts
  (176 requests including the document), with first contentful paint at 148–348 ms.
  This request count is development tooling, not the desktop delivery shape. The same
  code from `vite build` loaded as one JavaScript bundle and one stylesheet: three
  requests including the document, with local first contentful paint at 20–72 ms.
  `npm run build` rejects a production entry point requiring more than four initial
  assets. The macOS Tauri release package serves this production output from its
  bundled Node bridge on a private loopback port. A Tauri debug build opens Vite at
  `http://127.0.0.1:4175/`.
- **Local production host (HS2-587N4D).** `npm run prod` builds the client and a Node host
  (`src/local-host.ts`, bundled by `npm run build:host` into `dist-host/`) and serves `dist/` on
  `127.0.0.1:4175`, the same port as the dev server (`-- --host`/`--port` override), with the
  same local bridge as the dev server:
  `/__hotsheet` project open, API proxy, folder picking, migration, and the terminal and
  change-stream WebSocket bridge. It never loads Vite. Hashed assets are immutable, the document
  revalidates (`Cache-Control: no-cache` on `/`, `/index.html`, and every client route; HS2-XXENE2),
  and client routes fall back to `index.html`. The built `/ux-demo` catalog is available by default
  (HS2-EF4BGZ). Maintainer shortcuts: `server:rebuild`
  rebuilds the server and CLI, installs `hotsheet-cli` and `hotsheet-mcp` into Cargo's bin
  directory (`cargo install --locked --path`, so the installed binaries use the
  committed `Cargo.lock` that CI tests; HS2-YND25G), and stops the running machine server (found via the bridge's
  bootstrap store, `${HOTSHEET_HOME:-~/.hotsheet2}/server-bootstrap.hs2`) so the next project
  open starts the new binary, unless the production host owns that server (see pinned-server
  ownership below; `npm run server:rebuild -- --force` overrides); `dev:rebuild`
  runs it and then serves the dev client on `127.0.0.1`. **Remote launch (HS2-747RTD).** A
  browser host reachable from another device runs with `HOTSHEET_BROWSER_AUTH_MODE=remote`, and
  the server's explicit configuration picks one of three transports; none is a fallback for
  another:
  - **Tailscale Serve:** the host stays on loopback, and `hotsheet-cli remote serve start
[--port 4175] [--https-port 443]` serves it privately over tailnet HTTPS. It prints the
    `https://<node>.ts.net/` URL. `status` and `stop` complete the workflow (see
    [04](04-core-server-cli.md) §4.6.1). The Vite dev host accepts `*.ts.net` Host names only
    in remote mode, because Serve forwards the browser's Host header.
  - **Direct TLS:** `npm run prod -- --host 0.0.0.0 --tls-cert <pem> --tls-key <pem>` serves
    HTTPS and WSS from the host itself. Both files are required together, and only their paths
    are reported. The published client URL and banner use `https`, so the server issues
    `Secure` session cookies. A certificate from `tailscale cert <node>.ts.net` or any CA the
    devices trust works; renew it and restart the host before it expires.
  - **Direct HTTP:** `npm run prod -- --host 0.0.0.0`, unencrypted, by explicit choice only.

  The host refuses any non-loopback listener without remote mode. Its HTML documents carry
  their own stamped `Content-Length`, so a keep-alive proxy such as Serve stays in step
  (HS2-B8V0NT). Both debug and release rebuild scripts first check the installed
  web dependencies against the committed lockfile; a stale install reports the `npm ci` fix
  before Rust installation or any server stop (HS2-R0XY7S). The production host prefers
  **release** binaries (HS2-D2JQ9A): when
  `HOTSHEET_SERVER_BIN` is unset, it probes the release server's build/source revision and uses the
  release server only when current. The `--revision-status` probe waits as long as the binary is
  still running, up to the 90 s server start deadline, and fails at once when it exits, because on
  macOS the first launch of a fresh build or copy can wait seconds in a host-wide assessment queue
  (HS2-B74N07). It probes the CLI and migrator independently, preferring each
  current release binary and falling back to its current debug binary. Every chosen binary must
  match the workspace source and the selected server revision. If a required binary has no current
  build, startup requests a rebuild before project setup or migration can run. On Windows,
  selected server, CLI, migrator, and MCP shim paths use native `.exe` names. The
  private snapshot preserves those names for its server, CLI, and migrator copies;
  the development bridge and test fixture require binaries built from the current
  checkout (HS2-NRYAXT).
  The host compares an already running server with its selected build before opening a project
  and requests a supported quiescent restart for a mismatch. Every host on the machine shares one
  bootstrap machine server, so another host or a rebuild script can replace it with a different
  build (HS2-PCM11N); a protocol-compatible mismatch therefore never fails the open (HS2-46BKH7).
  When the server refuses the restart because it is busy, cannot restart safely, or still differs
  afterwards, the host opens the project through the running server, returns a `serverBuildNotice`
  that the client shows as a dismissible info banner (`ServerBuildNoticeBanner`), and retries the
  restart on a later open once a short cooldown passes or the server instance changes. The notice
  never instructs the user to run `server:rebuild` from a running host, because stopping the shared
  server is what starts the cycle. Only an incompatible protocol or store schema still blocks.
  **Pinned-server ownership (HS2-9AWEX5).** The production host's machine server survives dev
  hosts and rebuild scripts on the same machine through an ownership-aware lifecycle rather than a
  second machine server: two servers cannot host the same ticket store (the per-store index-writer
  lock refuses the second, and MCP/CLI discovery resolves one registration per store), so a
  per-profile bootstrap store was rejected. Instead the launcher label recorded on every
  registration (HS2-GWFEAA) marks the owner, and `local-host-snapshot` is the one _pinned_ label.
  A non-pinned host (`npm run dev`, the Vite dev bridge) never safe-restarts or replaces a pinned
  server: it opens projects through it as is, and when it would need a restart (an older protocol
  or store schema) the open fails with a message naming the owner and the deliberate relaunch.
  A pinned host that finds a server another host launched, even one with the selected build,
  restarts it onto its own snapshot when idle (silently deferred while busy) so the protection
  holds after a dev host started first. Two pinned hosts still reconcile against each other as
  above. `server:rebuild`, `server:rebuild:release`, and `dev:rebuild` end with an ordinary
  `serve --stop`, which the server refuses for a pinned owner with a message naming its pid and
  build; `prod:rebuild` is the production host's own deliberate relaunch and passes
  `--force`. The protection lasts only while a pinned host runs (HS2-FDTZX3): the host holds an
  owner lease, `<HOTSHEET_HOME>/instances/pinned-host.json` (`pid`, `expires_at_ms`), written at
  start, renewed every 60 s with a 180 s lifetime, and removed on a clean exit only while it still
  names that host. A restarted pinned host that adopts a same-build server writes its own lease.
  A lease is live while it is unexpired and its pid runs; with no live lease, an ordinary stop stops
  the server the host left behind (and says so), and a dev host may restart or replace it.
  That selected revision stays pinned for the host's lifetime: at startup the host copies
  its client bundle into a private snapshot under the machine home
  (`<HOTSHEET_HOME>/local-host-snapshots/host-*`) and serves from it. It launches its selected
  local executables from that build's shared, immutable binary generation
  (`local-host-snapshots/generations/g-<key>`). Later source edits and working builds cannot
  change a fresh browser's client bundle or the binary used for a server restart. The
  snapshot is removed when the host stops. Neither the snapshot nor the generations ever live in the OS temporary directory, where age-based cleanup
  (including macOS's daily `$TMPDIR` sweep and temporary-file passes) deleted a running
  host's snapshot so every page answered 404 (HS2-CDSDSR). Each snapshot records its owning
  process and generation in `.owner.json`. Each host start retires the snapshots of hosts that exited
  without removing theirs. A snapshot from before generations is retired only once no process
  still executes from it, keeping only the CLI alias open sessions may still name, and that alias
  folder is removed after 14 days.
  **Binary generations (HS2-AAG6JM, HS2-ZCP4QG).**
  - **Key and publication.** A generation's key is the SHA-256 of each binary's bytes, its
    executable mode and name, the platform, and the configured macOS development signing
    identity. Hosts of the same build reuse the same files, so a restart writes no binaries and
    macOS assesses nothing new. Each new executable cost 1.2–1.7 s at its first launch on an idle
    machine (HS2-Y66HJQ). A new build is staged with a copy-on-write clone where the file system
    supports it (APFS) and a copy elsewhere, then signed, then published by an atomic rename.
  - **References and lock.** A host records a reference (pid plus process start time) before it
    uses any path and drops it when it stops. One short lock serializes lookup, publication and
    eviction.
  - **Eviction.** A generation is removed only when all of these hold:
    - it is not among the two newest;
    - it was not used, and no owner was found gone, in the last 10 minutes;
    - no reference's process is alive with the same start time;
    - no running process (server, broker, migration or relay) executes from it;
    - no `com.smalltale.hotsheet2.terminal-relay*` LaunchAgent names it.
      An unreadable reference, process table or agent counts as in use, and on Windows, which has no
      cheap process table here, generations are kept. An evicted generation leaves its CLI name as
      an alias to the stable hook CLI for 14 days. Hard links are never used: unlinking another name
      of an executable during its first launch can kill it on macOS. If the
      served build disappears anyway, pages and assets answer 503 with the missing path and the
      restart step, and the host logs it once. An explicit rebuild/relaunch selects the new
      source revision (HS2-EFEWSC, HS2-6VQ5RV). Setup templates edited in the checkout after
      startup likewise wait for the relaunch: project open skips the setup refresh silently
      instead of showing a setup banner on every refresh or device (HS2-6VQ5RV). The MCP shim is not snapshotted: AI-tool
      configs persist its path, so the host exports the stable `target/{release,debug}/hotsheet-mcp`
      as `HOTSHEET_MCP_BIN` for setup to record (HS2-HNXE38).
      Explicit binary overrides remain authoritative. `server:rebuild:release` builds the release set,
      installs `hotsheet-cli` and `hotsheet-mcp` into Cargo's bin directory as `server:rebuild` does
      (HS2-4G2EA2), and stops the running machine server (refused while the production host owns it), and
      `prod:rebuild` runs it with `--force` before serving the production client on `127.0.0.1`.

- **UX catalog in production (HS2-ZF70Y9, HS2-EF4BGZ).** Development and production
  web hosts, including the desktop app's bundled host, always serve `/ux-demo`. The
  production host prints its catalog URL at startup. Older launchers can still pass
  `--feature ux-demo`, `--feature=ux-demo`, `--feature:ux-demo` or
  `HOTSHEET_FEATURES=ux-demo`. The Rust server and `hotsheet-cli` do not serve the web client.
  - GET and HEAD at `/ux-demo`, with any query or subpath, serve the built application
    document. When the browser opens that path, `src/main.tsx` hands the document to
    `src/ux-demo-entry.ts` to prepare the catalog root and dynamically import
    `src/ux-demo/main.tsx`. The development host uses its own source-module shell.
  - The catalog is a separate chunk loaded on demand. `npm run build` checks that a
    chunk contains the catalog entry and that startup scripts contain no catalog modules
    (`scripts/production-bundle-policy.mjs`, using the build's source maps).
  - The catalog is also available in remote browser auth mode. It renders deterministic
    fixtures and does not need the paired session used by the regular application.
- **Project and ticket deep links (HS2-RVSPQ9, HS2-BQ0ECV, HS2-R4209F).** The local client accepts
  `/?project=<registered-checkout-id|alias|absolute-project-path|ticket-store-path>` with an optional
  `&ticket=<slug|qualified-id>`.
  URL-encode each value; for example, `?project=ux-review&ticket=HS2-ZEF6XD`. The old
  `store=` key remains an alias; when both keys have values, `project=` takes precedence.
  After remembered projects settle, it opens and selects the requested project, including when
  the browser has no saved project session but another client registered it on the server. When
  a ticket is supplied, it fetches the exact ticket and opens the workspace reader. Invalid or
  inaccessible targets show an error toast. The URL can be loaded in a fresh tab with no saved project
  session. The running dev or production host writes its loopback origin to
  `${HOTSHEET_HOME:-~/.hotsheet2}/client.json` as `url`, with `pid`, `started_at`, and `id`.
  Local tools should check that the PID is live and the URL responds before using the record;
  graceful host shutdown removes only its own record. The file does not contain the server
  secret. Desktop `hotsheet://` URL registration and dispatch remain pending (HS2-J181T9).

- **Render budgets.** Development builds expose root render-pass and DOM-mutation
  counters to browser tests. Polling responses that do not change observable state
  must cause zero render passes and zero DOM mutations; tests also budget intentional
  transitions and no-op interactions from an explicitly loaded, quiescent baseline so
  late project initialization is not attributed to the event under test. A permission
  request announced by long poll produces exactly one render with visible DOM mutations.
  A test can reset the counters with tracing on. Each later pass then records its
  signal-writing call site, so a failed zero-render budget names the work that rendered
  (HS2-FJG36Y). In particular, activating an already-selected,
  fully loaded ticket again performs no detail request, render pass, or DOM mutation;
  capture-phase pointer handling prevents the click from starting the editor's blur
  lifecycle, preserving focus plus draft state. This makes broad Kerf render
  dependencies fail loudly instead of becoming
  focus, scroll, or animation regressions. Development builds enable Kerf's
  value-only-render and list-rebind warnings plus throwing list invariants. They also
  emit `hotsheet:interaction-timing` after the next painted frame for project/view/mode
  navigation, ticket selection, Up Next and status changes, bulk changes, and permission
  decisions. Each event reports state-update and painted-UI latency against a 100 ms
  budget. Ticket selection
  measures the immediate row response; its asynchronous detail fetch and inspector presentation
  are a follow-up rather than blocking the interaction sample. Optimistic list and inspector
  ticket mutations are committed in one reactive batch. Every browser run of the
  138-ticket profile pins that each primary path reports a budgeted sample; `npm run test:performance`
  enforces the 100 ms update and paint budget on one worker as the median of three warm rounds
  (HS2-WGZMQE), and HS2-T6KRJV tracks selection, Up Next and status paints near that budget. Render events include cumulative
  counters plus per-pass deltas so a captured storm distinguishes reactive rerenders
  from unrelated DOM activity. Project refreshes remain deferred while any
  Web Awesome select is open, including the new-ticket composer, so a background
  ticket column move cannot replace the control or dismiss its popup.

- **Development latency monitor (HS2-ZGBQ5Q).** Development builds flag slowness
  automatically, from the user's point of view. An action is too slow when the time from
  a click (or action key) until the result has painted exceeds **150 ms at peak** or
  **100 ms on average** over the last 20 samples (judged from 5 samples; an average
  violation reports once per crossing and re-arms after recovering). Separately from the
  explicit `hotsheet:interaction-timing` call sites, the monitor times every trusted
  click and action key (Enter, Escape, Space on non-text controls, Cmd/Ctrl shortcuts).
  It attributes the API requests that start within 50 ms of the event, or later but
  before that 50 ms timer could run because the interaction's own work kept the main
  thread busy, and waits for them, then the next paint. Requests for expected long-running work (AI turns and drive
  connections, terminal launch, setup and migration, uploads, command runs, lifecycle,
  sync, project open) are not waited for, so only their immediate feedback is judged.
  Every API request other than idle long polls is also judged on its own against the
  same budget. Timed server routes return `Server-Timing: handler;dur=<ms>`, so each
  report separates server handler time from browser, bridge, or queueing time.
  In development, the project API bridge appends `bridge`, `bridge_queue`, and
  `upstream` durations to that header and a random trace id. The local production
  host's bridge (`createDevApp('local-host')`) keeps every local endpoint but adds
  neither, and does not serve `/__hotsheet/dev/latency` (HS2-EA1RJC). Request reports
  record dispatch-to-headers, body read/parse, next paint, and the browser's
  Resource Timing pre-request interval when available. The fields are absent
  when the corresponding stage cannot be observed. Route labels template ids
  out (`GET /checkouts/{id}/tickets/{id}`); reports never include request bodies,
  secrets, or full URLs.
  Each violation produces:
  - a `[hotsheet dev latency]` console warning with the full detail;
  - a non-blocking, dismissible Web Awesome warning toast (bottom-start, 8 s, one at a
    time, where a request report never replaces a showing interaction report);
  - a debounced, event-driven POST to the dev bridge's `/__hotsheet/dev/latency`. The bridge
    prints a warning in the dev-server terminal and appends one JSON line per report to
    `${HOTSHEET_HOME:-~/.hotsheet2}/logs/dev-latency.jsonl` (override with
    `HOTSHEET_DEV_LATENCY_LOG`). `GET /__hotsheet/dev/latency` returns the most recent 200 reports
    with the log path, and `window.__hotsheetDevLatency.reports()` lists the page's last 100.
    Nothing polls.
    The monitor is loaded only from the development diagnostics entry and is excluded from
    production bundles (`check-production-bundle.mjs` fails the build if it leaks). Under
    browser automation (`navigator.webdriver`) it stays off unless
    `localStorage['hotsheet-dev-latency']` is `on`; `off` disables it in a developer browser.

- **Server-busy indicator.** A decorative full-width strip pinned to the top of the app's safe area
  ripples a row of yellow (the Up Next star color) bars while the server is busy, so activity
  is apparent without hunting for a spinner (HS2-MW1V3M). It is a `position:fixed` overlay that
  allocates no layout space, is inert to the pointer and assistive technology, and is driven by
  the count of in-flight authenticated server requests — **idle long-poll event streams are
  excluded** so a quiet app reads as idle, as is silent background revalidation of an
  already-painted warm project (see _Warm project tabs_, HS2-AZZ9TF) and the permission
  reconciliation every change-stream resync or permission event runs across all open projects
  (HS2-7G3C19), and a short linger after the last request settles
  keeps rapid bursts from flickering. Each bar is 3px wide with a 2px gap and scales from 1px to
  4px on a staggered cycle; the bar count fills the viewport width and is recomputed only on an
  actual (debounced) window resize. Animation honors `prefers-reduced-motion`.

- **Ticket collection motion.** A status change lifts the moving ticket into a
  fixed, workspace-level overlay so it can cross column scroll and clipping
  boundaries while the source and destination siblings close and open their space
  together. A newly created ticket first lets its siblings slide apart by exactly
  the new row height, then fades into the reserved space, including when it is the
  first visible ticket. Ticket-owned scrollports disable browser scroll anchoring so
  native anchor correction cannot cancel this measured movement; Hot Sheet's explicit
  scroll restoration remains authoritative. A departing ticket fades
  out before only its source siblings close the gap. Overlay identity and temporary
  hiding survive reactive DOM morphs without duplicate cards. Visual-only ghosts
  stay on a fixed layer clipped to the live ticket workspace and, while the bottom drawer
  is open, to the drawer's top boundary; filtering or moving tickets therefore cannot paint
  transition clones over terminal tabs or content (HS2-29T4D8). The layer remains below every
  modal/dialog backdrop, so opening a dialog during a move cannot paint the moving card over
  the dialog. Ghost layers are removed with their animations. They expose
  motion-specific identifiers rather than ticket-row roles, actions, or slugs,
  and isolate their visual text from document text queries, so ordinary ticket
  selectors, text search, and assistive technology continue to see one real row.
  Pure inspector, sidebar, or viewport layout shifts never trigger collection motion.
  Queue, Backlog, Archive, and ticket-error views have distinct motion scopes, so
  replacing a whole collection never creates per-row transition ghosts; within-view
  ticket arrivals, departures, and moves retain their normal motion. Collections above
  100 rendered tickets also bypass geometry capture and transition ghosts, keeping
  search responsive when it replaces a fully rendered large queue (HS2-E76C4K). Likewise a bulk
  arrival — more than a dozen rows filling a collection at once, as when a project or view loads into
  an empty list — renders directly instead of ghost-fading each row, whose per-row clone and forced
  layout read blocked the main thread for seconds (HS2-8Y2XST). Bulk edits of more than a dozen
  tickets also render directly, including optimistic updates and server reconciliation, so moving
  a large selection does not measure and animate every card (HS2-GAJHRC). The first bulk action
  starts in the click event and publishes its optimistic rows with menu dismissal in one render;
  later actions for the same project still wait for the prior result.
  Reduced-motion users get the final layout immediately.

- **Field-aware live editing.** A ticket refresh merges fields that the user is not
  editing immediately. An active text draft adopts a remote-only update when still
  untouched, preserves a local-only edit, and stays quiet when both sides converge.
  When both sides changed the same text field (details, title, blocked reason, or a note),
  the client three-way merges them by line, then word by word inside any line region both
  sides changed (HS2-R8TYCG): edits to different lines or to different words of one line
  (a title, say), or one side's append, combine automatically, and the merged text flows
  into the open editor (even while it has focus, as long as the user has not typed past the
  saved text) and is saved. Tag edits merge as additions and removals. Only an overlapping
  change to the same words, two different insertions at the same point, a word inserted
  right next to a word the other side replaced, or two different
  values for a scalar field, opens a reconciliation surface with the remote
  and local versions plus an editable merged value (HS2-A4XCXE). A draft typed on top of an
  older value is rebased onto the ticket's current value before it is sent, so a save never
  silently overwrites a concurrent edit to the same field. Whole-ticket concurrency
  token failures use the same comparison: unrelated field drift is rebased and retried
  against the fresh token, up to four times, so token churn from an actively working AI
  (lease renewals, notes) cannot roll an edit back. The client recognizes such a failure
  only by the 409's typed `code: "ticket_changed"`, which every expected-token refusal
  carries whether its message names a Markdown ticket's slug or a provider issue
  (HS2-9S8CV1); any other 409 is shown as a failure and never retried. Linked (stacked) ticket readers use the
  same merge-and-retry path. Single-ticket edits are
  serialized per ticket: each edit bases off the previous edit's committed concurrency
  token, so a user's own rapid sequential edits (e.g. setting a priority then the
  description right after creating a ticket) are last-write-wins and never self-conflict,
  while a genuine concurrent external write to the same field still surfaces the
  reconciliation surface (HS2-K9SG2R). Each pending edit also settles on its own over the
  last server-confirmed copy (`ticket-edit-overlay.ts`, HS2-1YA4BP): an older edit that meets
  a stale-token 409 after a newer edit was made still retries and saves its own fields; a
  failed edit, superseded or not, rolls back only its own fields to the confirmed copy while
  newer edits stay shown, and its error stays reported even when a newer edit to that ticket
  then saves.
  A bulk write (a group, tag or status change for one
  or more tickets, such as a drop into a ticket group) shows its change at once but, for a
  ticket with a single-ticket edit still in flight, sends only after that edit commits and
  with the token it committed, so a drop into a column followed at once by a drop into one
  of its groups keeps both changes instead of the second being refused as stale (HS2-55RC78).
  The other order holds too (HS2-KFRRYD): a bulk write reserves each of its tickets in the
  single-edit queue, so an edit made while it is in flight is sent after it with the token it
  committed. Each bulk operation is a pending edit over the confirmed copy, so a saved response
  becomes that copy and the next edit's base, and a failed bulk write returns each ticket to
  that copy with any newer edit still shown, never to the rows it captured before.
  Background refresh also leaves
  an in-flight or queued autosave draft alone; the write response and token retry path
  distinguish this client's earlier partial save from a genuinely competing edit.
  Every project refresh — event-driven or direct, such as the one after an attachment
  upload — waits for this client's in-flight ticket writes before reading, and a write
  that begins mid-refresh drops that refresh's results. A read that raced a save therefore
  never lands afterward carrying the user's own older text, which would otherwise look like
  a remote edit and raise a spurious merge prompt (HS2-RE1PS6).
  Index and source refresh failures have a separate application-banner owner from ticket
  mutation failures (HS2-4Q44N2). A successful background refresh clears only its own
  failure; a refused save and its draft remain visible through that refresh until the
  error is dismissed or a later user action supersedes it. Switching projects clears
  both banner owners so the former project's error cannot reappear.
  The focused textarea is the live draft: workspace and reader editors publish keystrokes into
  their draft signals at typing pauses (150 ms) instead of re-rendering the workspace on every
  key, and every finish, save, submit, editor switch, refresh merge, ticket switch, and page hide
  flushes pending drafts first; the title's auto-height mirror still updates per keystroke
  (HS2-EQTXTJ). Linked (link-opened) reader frames do the same for details, note, and
  blocked-reason drafts, coalesced per frame and note; closing a frame and reconciling a
  frame's save or conflict flush them first (HS2-WV0VPE).
  The new ticket dialog's title and details fields do the same: each key shows in the native
  field at once, and the composer draft (which every app render reads) catches up at a 150 ms
  typing pause. Leaving a field, Enter or Create, Minimize, a close request, the project session
  save (page hide, project switch, its timer), and `submitNewTicket` flush pending text first;
  dismissing the draft drops text typed during the exit motion (HS2-458QGG).
  The other dialogs over the ticket list do the same (HS2-VX4PW6): the New and Rename Group name,
  the note metadata timeline summary and confidence, Prepare Terminal Text, the AI conversation
  composer and the desktop remote address and device name. A key that changes another control
  publishes at once, so it never lags the text: the first key or a key that empties or fills a field
  enables or disables Create Group, Send or Send Text, and a key that reaches or leaves a
  duplicate group name shows or clears its error. Focus loss, submit or Enter, each dialog action,
  history recall and a close request flush pending text; Cancel and dismissal drop it. A pending
  conversation draft lands in the conversation where it was typed. The Not Working note joins the
  `flushDraftInputs()` registry, so the session save and page hide carry every typed key, and a
  dismissed report drops text still waiting for its pause.
  The workspace search field works the same way: plain typing, including the first character
  typed into an empty search, reaches the app's search projection at a typing pause and then
  searches at once, so the field paints each key immediately and the list keeps its rows until
  the pause (HS2-XQ3FZW). Enter ends the pause and searches at once; committing or removing a
  chip and clearing the search publish immediately; opening the saved-view dialog, restoring a
  saved view, and switching projects flush pending text first. Edits inside the search field
  do not refit the workspace toolbar; the search slot's own resize does. A project
  switch restores that project's visible search editor with its search state before its
  asynchronous refresh, so neither an old query nor a delayed restore can overwrite an edit
  in the newly selected project (HS2-RDFY4A). A saved non-empty query always restores with
  its search open at the full expanded width on one line, even when the session recorded it
  closed or predates the open flag (HS2-C5Y899). The field's render reads only
  Kerf's structural `SearchFieldModel.structure`, and the typed date-filter prefix reaches the
  date helper through a bound attribute, so keystrokes do not re-render the workspace
  (HS2-X72PD6). The helper uses native labeled date and time inputs, with Enter applying
  the chosen value in both the workspace and saved-view form (HS2-GEFM29).
  Text fields (details, title, blocked reason, notes, in the inspector, the reader, and
  linked readers) never write to the server while the user is typing. Keystrokes update the
  controlled draft and, after a 150 ms debounce, a local recovery copy in `localStorage`
  keyed by project, ticket, field, and note id, stored together with the value the edit
  started from. The single server write happens when focus leaves the editing surface,
  when the page hides, or when the app finishes the edit explicitly, and it merges against
  that edit-start value, so one editing session produces one write (and one git commit)
  instead of one per pause, and nothing this client typed can come back as "their"
  version. Clearing a title supersedes any partially deleted text in the save queue.
  A blank or whitespace-only title stays in the open editor and is never sent to the
  server. Reopening after a blank edit starts from the saved title (HS2-8WVSR1).
  Changing to the compact layout finishes a focused inspector Details edit
  before removing its textarea so the same draft appears in the pushed reader (HS2-T25VJF).
  Reopening an editor whose local copy differs from its base restores the copy on
  the same base (a toast says so); if the ticket changed meanwhile the copy is merged when
  the edits are disjoint. When the same text changed, the copy is never discarded: the
  editor opens on the current value and the field-conflict card shows both versions; the
  copy survives reloads and selection changes until the card is resolved (Use Theirs, or
  a successful Apply of the merged value) (HS2-7D3MPP). The card sits beneath the field it
  resolves in the Info section (Details, Blocked Reason, Tags, the metadata selects, or the
  edited note), so it never moves the control being clicked and a double-click into Details
  lands in the editor; a title or Up Next conflict, and any conflict while another section or
  the loading placeholder is shown, stays in the inspector header (HS2-3TSEAX).
  A link-opened reader keeps the same local copy for its own frame, keyed by that frame's
  project, qualified ticket, field, and note id, so an ordinary browser crash or reload
  before focus loss leaves the text for the next open of that editor, stacked same-slug
  readers in different projects never share a copy, a restore conflict shows in that
  frame's own card, and a landed save clears the copy it committed (HS2-R6QW4C).
  Conflicts are resolved automatically whenever both edits can be kept (HS2-JJ3R1G).
  The card appears only for edits that overlap. Every path runs the same three-way merge
  with the edit-start value as its base: a restored copy, a save rebased before sending,
  a save answered by a stale-token 409, and a live refresh into an open draft. The merge
  takes the side that changed, or the shared result when both changed alike. Disjoint
  lines combine, an overlapping line region retries word by word with whitespace kept
  exactly, and tags merge as a set. A merge that combines both sides is announced once
  through the app toast: "Merged your edit with a newer change to Details." A restored copy
  reads "Restored an unsaved edit and merged it with a newer change to Details." Neither
  blocks the editor. A merged restore opens on the combined text with the current value as
  its base, so its focus-loss save writes once against the current token. Before this
  change, the restore said only "Restored an unsaved edit."
  A copy whose merge result the server already holds (the merged save committed just
  before a reload) is cleared instead of restored. A copy stored without a merge base
  cannot be merged, so it opens the card. The conservative choice for a single-line title
  stands: different words merge, but adjacent or same-word edits still ask. A
  successful save or an explicit cancel clears the copy; tag chips remain immediate
  discrete saves (HS2-RE1PS6): adding or removing a tag saves at that moment, like category or
  status, so selecting another ticket, hiding the page or closing right after cannot drop it
  (HS2-H0YBEE). A focus-loss save sends only what was typed before focus
  left: text typed after the user returns to an editor whose save is still in flight is
  kept for the next focus loss, and that save's answer does not close the editor while it
  has focus or unsaved text. Page hide saves an open edit and leaves the editor open; the
  next blur saves later typing on the committed token. A failed save shows the error,
  keeps the text and its local copy, and reopening the editor restores the copy for retry.
  A focus loss after a failed save retries it even with no new typing, so the editor
  stays open on the text while the save keeps failing and closes only once it commits. This
  holds for every ticket text editor (Details, note, blocked reason, and title in the
  inspector and reader, and Details, note, and blocked reason in a linked reader) and for a
  save that failed at page hide, whose local copy also stays until the retry commits. The
  focus-loss autosave remembers the failure by its recovery destination (project, ticket,
  field, and note), so the retry never reaches another ticket or note. It never runs while a
  field conflict owns the edit: the inspector's conflict card, or a linked reader frame's
  own card. New typing in that field settles the card instead of resending the draft over
  the other edit. Once the text matches the ticket again (after Use Theirs or a successful Apply)
  it sends nothing (HS2-SJ5TCW, HS2-Y0VRXR).
  When a reader switches between desktop and phone, a focused Details draft stays open
  with its focus and text selection. Back saves the draft to its owning ticket before
  unwinding that frame (HS2-N2Q5VQ).
  The new-note composer also keeps its draft, focus, and selection when its reader
  changes presentation. Resizing does not post the note. Leaving the composer or
  selecting Add Note still finishes the draft (HS2-D10DF6).
  A linked reader's Details, note, blocked-reason, title, or tags save first auto-resolves a
  concurrent remote edit with the same three-way merge as the inspector. Only a real
  overlap that cannot merge shows the inspector's `TicketFieldConflict` card. That card is
  the same component, placed beneath the field it resolves (or under the title) in that
  frame (HS2-3TSEAX). The frame takes the remote ticket, and the card keeps the user's text
  as "Your version" with an editable merge. A focus loss closes nothing the card owns and
  writes nothing. Moving focus from Details into its card keeps the editor open. Use Theirs
  keeps the remote text without a write. Apply Merged Value saves the merge once to that
  frame's own ticket. Either choice settles the field's local recovery copy, Apply only
  after its save commits (HS2-JT2AFG).
  When attachments, reader restore, or another update refreshes the frame's ticket,
  dirty Details, blocked reason, and existing note edits keep the text they were based
  on. The next save compares that base with the refreshed ticket before writing. A
  disjoint edit merges on the current token, and overlap opens the same conflict card
  without a write (HS2-X7TXDG).
  On the compact reader, a pending attachment confirmation clears the conflict card so
  Use Theirs and Apply Merged Value stay visible and reachable (HS2-TDXW0B).
  Pressing either choice leaves focus where it is until the click, so the edit's focus loss
  cannot re-render the frame and move the card out from under the pointer mid-press. WebKit
  never focuses a pressed button, so the press used to land beside the card. The click then
  moves focus to the choice, exactly as a focusing press would, before resolving (HS2-MC83G8).
  Because focus moving into a card keeps its editor open without saving, text typed in that
  editor just before the choice is still queued. Resolving any card (the inspector's, the
  workspace reader's, or a linked reader frame's) drops that queued text through one shared
  path, so a later focus loss, ticket switch, or page hide never sends it over the chosen
  value (HS2-A51MNY).
  A refresh of the ticket while a card is open can derive the same conflict again: the
  same field, over the same local text. The open card is then left as it is. It keeps
  the merge the user is writing and the remote text that merge was built against.
  Apply Merged Value therefore saves that merge, rebased onto any newer remote text, and
  never the user's local draft (HS2-GDDXDH).
  A recently viewed ticket shown from cache and refreshed after an edit began is
  reconciled like a live refresh, so the blur save uses the refreshed token and an editor
  with nothing typed adopts the refreshed text (HS2-7D3MPP). Sometimes a list refresh would deselect the ticket being edited,
  for example when another worker completes it or it leaves the active filter. Its unsaved
  edit is then saved to that ticket first, while the ticket is still listed and selected.
  Only after that does the refresh remove it, so the edit is never dropped. A refresh that
  keeps the ticket listed does not write mid-typing (HS2-QW3PGE). A bulk change (or its
  undo or redo) that moves the open ticket out of the current view follows the same rule:
  an edit typed while the change was in flight is saved to that ticket before the selection
  prune deselects it, never cancelled; with nothing unsaved the prune is immediate
  (HS2-41KEQD). Switching project tabs follows the same rule: before the next project
  becomes active, the open ticket's unsaved edits are sent to that ticket in its own
  project, a recovery copy is kept of text typed while a save was already in flight, and
  the queued saves are cancelled, so nothing is dropped and nothing is written into the
  next project (`clients/web/src/features/project-switch-edits.ts`, HS2-6DN83Q).
  The freeform blocked reason uses the same silent blur-flush path and is the single source
  of truth for blocked presentation: a non-empty reason persists and shows the badge/rail,
  an empty edit sends `null` to clear it, and the authoritative response exits
  editing without making the text disappear. An existing blocked-reason surface enters
  that editor on double-click. Existing blocked reasons and ordinary notes do not add
  redundant per-item Edit buttons; their content surfaces support pointer plus
  Enter/Space keyboard entry instead.
  Below the blocked reason, the Info tab of the sidebar and rail Inspector and of the modal
  ticket reader (HS2-15PE59) shows a **Blocked By** section for dependency blockers
  (HS2-CHH28E). A Kerf `ListHeader` holds the count and a
  logical-end action, "Add Blocker…". Each blocker is a Kerf `ListActionRow` showing its
  number and title. A blocker that is completed or verified shows a Done status, and one
  that no longer resolves says it is unavailable. The row's primary action opens the
  blocker through the qualified `@project/connection:native` route. Its trailing button,
  "Remove <number> as a blocker of <number>", removes that dependency and reports a
  failure in a toast. "Add Blocker…" opens "Add Blocker to <slug>". The dialog searches
  the inspected project with the shared `TicketReferencePicker` and offers only other
  tickets from the same ticket source, because `blocked_by` holds native ids from the
  ticket's own source. Visible matches remain actionable while a refined nonempty query
  loads. Selecting one keeps that choice when the search response arrives, and clearing
  the query clears the matches (HS2-VCSX94). The dialog refuses an existing blocker
  locally. A server refusal, such as a self-block or a dependency cycle, stays in the
  dialog. Every write rereads the ticket and replaces `blocked_by` through the checkout
  ticket route with its `expected_token`, retrying once after a concurrent edit so another
  client's blocker is kept. A source
  without the `dependencies` capability, or a ticket the person cannot update, keeps the
  action mounted but disabled, and its reason names the provider. In the reader the section
  edits that reader frame's ticket: the workspace reader's selected ticket, or a linked
  reader's own ticket, written to its own checkout and shown in that frame, as the reader's
  other edits are (HS2-KRVWKF). Only the top reader can edit. The dialog renders inside that
  modal reader, so it opens above the reader and stays interactive, and Escape closes only
  the dialog.
  Rendered Markdown fields — ticket details and editable notes, in the inspector and the
  reader alike — enter their editor on a **single click** (or tap), with Enter/Space as
  the keyboard entry (HS2-H1K9YY). A click that starts on a link, ticket reference,
  attachment/gallery button, enabled form control, or other control inside the rendered
  Markdown performs only that control's action and never starts editing; Enter on a
  focused nested link likewise follows the link. A drag that finishes a text selection
  and a modified click (Cmd/Ctrl/Shift/Alt) do not start editing either, and the repeat
  press of a habitual double-click keeps focus in the editor the first click opened.
  Pressing a field closes another open editor before the button is released, and the
  re-flow can move the pressed field out from under a pointer that did not move; a still
  click still opens the pressed field, while a drag does not (HS2-628K80). Opening an
  editor re-flows the panel as well: when the editor is shorter than the rendered
  Markdown and the panel is scrolled to its end, other content moves under the pointer.
  The repeat press of a double-click near the first press still stays in the editor that
  click opened, and its click and double-click open no other note or prompt
  (HS2-JFWZPR). Pressing the
  Markdown editor's expand toggle keeps the source focused, because WebKit never focuses
  a pressed button.
  Rendered GFM task-list checkboxes stay read-only. The plain-text blocked reason and the
  ticket title keep double-click entry.
  Ticket numbers in a read-only blocked reason are links, the same ticket references
  Details and notes render (HS2-HYGBAQ): the reason stays plain text, no other Markdown is
  interpreted, a click or Enter on a link opens that ticket, and a double-click or Enter
  that starts on a link never opens the blocked-reason editor.
  On phone-width inspector and reader surfaces, a static ticket title occupies at most
  three lines until the user chooses **Show full title**. The disclosure expands and
  collapses independently for each ticket and presentation across updates. Wide layouts
  show the full title, and the title editor still grows to show its draft. The title edit
  gesture keeps focus in the title field of the same header, including the pinned phone
  reader header (HS2-3NGSFG).

- **Ticket claims.** Ticket rows show a yellow Kerf `LoadingSpinner` (the live-work indicator)
  directly after status only while a worker holds a non-expired claim lease. Since Kerf beta.139
  the spinner turns its whole SVG box with `transform`, which WebKit and Chromium composite, so
  an idle app with live claims does no per-frame repaint or style work (HS2-Y913AE, KF-M4WWRW;
  HS2-GFZYCZ briefly used an indeterminate `ProgressRing` while Kerf's spinner repainted every
  frame). Started tickets without a lease remain
  unclaimed, and old `claim_count` values never imply presence. A local one-shot expiry timer removes stale indicators without issuing
  polling requests; claim/release changes otherwise arrive through the shared live-update
  channel. When a live claim has an on-track ETA, a progress ring of the same size replaces
  the spinner in that slot; the time-left label remains after the holder name. An overrun
  keeps the spinner and shows `Soon`. Long worker IDs are clipped only in the row display;
  hover and assistive technology retain the full value.

- **Started phase.** List rows, column cards, and the ticket inspector show the optional phase label
  inside the Started badge. Other status labels remain hidden on column cards because the column
  already names their status. `Final testing` remains visible after a worker releases
  the claim to wait for remote CI; the live-work indicator and worker name still follow the lease.
  Legacy Started tickets without a phase keep the plain `Started` label.

- **Custom project commands.** The sidebar renders machine-local typed command
  definitions as collapsible groups with running feedback, stop confirmation, latest
  outcome, and press-and-hold details or launch history. Program commands run as owned
  Jobs (HS2-YT619Z). The sidebar reads the hosting checkout's shared, event-backed Jobs
  page by the server-derived command key and owned `project-command` kind. It shows the
  newest unfinished Job, including queued or cancelling work, or the newest retained
  result when none is active. Clicking an active command asks the existing stop
  confirmation, then cancels that exact Job. Holding the button selects the same Job
  into the shared Job Inspector (right rail or phone page with Back), where the Output
  disclosure reads the bounded feed and the terminal result shows its exit code when
  available. A newly accepted Job receipt remains visible through an older list read;
  later `jobs_changed` events and reconnects reconcile it without timer polling.
  The sidebar does not link a Job to the selected ticket. A project with no command Job
  key, such as an older hosting server, keeps its compatible program-run dialog. The
  legacy shell and AI launch history remains available on all servers. The sidebar and Project Settings › Commands
  show ungrouped commands first, followed by named groups in first-seen order and each
  group's stored command order (HS2-K1PXHX). The disclosure arrows of Project Commands and
  each named group are borderless nested glyphs. They end on the same column as the
  command rows' trailing type icons, at every width (HS2-F3FTCF). Kerf's toggle `ListHeader`
  shares the `ListItem` content inset (KF-HZKKK9). Shell and AI commands record each launch
  instead of output: press-and-hold lists recent launches with their time, an AI launch's
  queued ticket (its slug opens the ticket and closes the history; a loaded ticket also
  shows its title and current status), and a shell launch's terminal; with none it says
  Never run (HS2-PWNPM2). A launch record that fails for any reason except an older
  server without the route shows the error instead of leaving the history silently empty.
  A hold is a press of at least 550 ms, measured between the pointer events' own
  timestamps, so a busy page that runs the hold timer late still opens the history on
  release instead of dropping the hold, and the click that ends a hold does not run the
  command (HS2-1TXYXS).
  Definitions are edited in Project
  Settings through a responsive master-detail editor with add, reorder, delete, typed
  target fields, validation, and debounced autosave; raw command JSON is not exposed as the
  primary editing interface. Add group opens an in-app New Command Group dialog with a blank
  controlled name, explicit Create Group submission, Cancel/Escape, and retained empty/duplicate
  validation (HS2-WMZ6Z5). Creation keeps the opening project as its destination.
  Command rows are a selectable settings list (HS2-8VAEM7, HS2-JK2XD0): click, Cmd/Ctrl-click
  and Shift-click select through the shared settings selection, kept per project; dragging a
  selected row moves the whole selection, and dragging an unselected row selects just it. No
  row has its own "…". Right-click, Shift+F10 or the context-menu key, and the workspace
  toolbar's "…" ("More Actions for Selected Commands") open one selection menu: Edit, Schedule…
  or Manage Schedule… (an AI command where scheduling is available) and Delete for one command,
  or Delete N Commands for several, which removes them in one draft change and one autosave and
  selects the next command. Double-click edits. Rows a reload drops leave the selection.
  Each project keeps its own pending save, and hiding or unloading
  the page flushes every pending one with a `keepalive` write to preserve an edit made just
  before a reload or tab close (HS2-25HAK3). The browser keeps an increasing command write
  sequence in session storage across reloads; the server rejects an older write from that editor
  session after a newer one commits (HS2-HRN55S). Command and kept-group reads also provide
  persisted-content revisions; writes must match their last read revision, so another tab's
  changes produce a conflict instead of a silent overwrite. The editor keeps its draft and
  asks the user to copy it before reloading current settings (HS2-X2A3C1). A refused command or
  group save, including that conflict, is also announced in one toast ("Could not save command
  settings. …") while the editor keeps the reason inline until the next save; an invalid draft
  stays field feedback only (HS2-M4P3QM). A late save result
  cannot replace a newer local
  edit or a reopened project's settings; group writes run in edit
  order and an in-flight group save keeps an older refresh from discarding an empty group.
  `Add group…` and `Add command…` stay disabled until the project's first command settings read
  has supplied both revisions, so no write is sent without one. A refresh that read the server
  before a save started or settled is ignored for that save's revision and groups, so it cannot
  rewind the next write into a conflict with this tab's own save (HS2-A6K8D5).
  Until that first read lands, the editor body shows Kerf's busy `EmptyState` ("Loading
  Commands"), never the "No custom commands yet." empty state. If the first read fails, a danger
  `StateBanner` ("Commands could not be loaded.") shows the reason with a `Retry` action, which
  returns to the loading state and reads again; any later successful refresh also clears it. A
  failure after the first load stays in the editor's status line (HS2-BZKTDC).
  Definitions persist to `<project-root>/.hotsheet2/settings.local.json`. Native
  `program` definitions execute an exact program plus argument array as a Job. The
  optional server-derived Job key identifies the program in reads and is excluded from
  settings writes. Portable `shell` definitions store command text and resolve the
  current machine's shell only at run time. Running a shell command creates a terminal named for the command, selects it, and opens the bottom
  drawer so output and subsequent interaction remain visible. A terminal-list refresh never
  disables or discards that launch action; only a create already in flight suppresses a
  duplicate click. If the detached broker has
  exited during its empty five-minute grace, the server relaunches it transparently before
  opening that terminal. `ai` definitions store the prompt plus an optional provider/model/
  effort override, never a hard-coded Hot Sheet executable or CLI argv. Their shared
  hierarchical selector starts at **Project Default**, follows later project-default changes
  while inherited, and offers the same provider catalog, compatible effort choices, and
  exact-id `Other…` dialog as Drive. The optional override round-trips through project-local
  settings and is included in the best-effort `$hotsheet` turn notification.
  Clicking one creates an urgent Up Next task whose title is the command label and whose
  details are the configured prompt. An idle, sendable connection for the command's AI
  provider or the project default receives `$hotsheet` so it can re-read the prioritized
  queue. If that provider has no eligible connection, the client checks the project's
  Backup AI Providers in order. The selected backup uses its own model, effort, and
  permission settings even when tool discovery has promoted it to the effective default. An accepted signal records the responding provider in run history.
  Ticket creation remains authoritative when no connection is available or the single
  notification attempt fails (HS2-3WZT3W). Optional icon/color metadata controls the sidebar presentation.
  Each AI command also has an optional **Action** in its editor (HS2-17Y2EC), with the
  same options and semantics as a schedule's action: **Create Ticket Only**,
  **Auto-Start in a New AI Session**, or **Reuse or Start an AI Session**. Unset (the
  editor's **Create Ticket and Notify an Idle AI Session** default, which every existing
  command keeps) is the click described above. With an explicit action, a click asks the
  host to run it through `POST /checkouts/{reference}/commands/{id}/ai-run`: the host
  creates the same command ticket and, for a session action, claims that exact ticket
  under the selected session worker and hands it off using the same ordered providers
  as a scheduled occurrence. A failed handoff leaves the
  ticket queued and unclaimed with a note, and the response names the reason. The run
  joins the command's run history. The sidebar button's tooltip begins with the effective
  click action. Headless callers set the field with `hotsheet-cli settings set commands`
  and run it through the same HTTP route.
  Manual and scheduled AI command tickets carry the stable `hs2-command:<command-id>`
  provenance tag (HS2-G5J2E7). Scheduling is checkout-local and supports one-time,
  every-N-minutes, hourly, daily, weekly, monthly, yearly, and selected-date
  recurrences with bounds and date exceptions. Every eligible occurrence creates the same highest-priority
  Up Next task before any AI session is asked to work it; an incomplete ticket
  from the same command skips that occurrence. A one-time occurrence missed while
  the host is offline creates its ticket on return. A missing daylight-saving
  wall time runs once at the next valid local minute, and a repeated time uses
  its first occurrence. An occurrence's local date is its durable identity, so
  a restart or delivery retry cannot create a second ticket for it. The local
  schedule API lists the next three instants and recent outcomes; a draft can
  request the same preview without saving.
  **Starts now, never ends (HS2-ZRRBCP).** A new repeating schedule needs only
  **Repeats**, **Every** and its kind's own fields (Weekdays, Month, On, Days).
  It starts when the form opened (**Starts** and **Start Time** default to that
  date and minute in the viewer's zone, for every kind) and never ends (**Ends
  On** is empty, inclusive when set, and **Max Runs** is empty). Starts, Start
  Time, Ends On, Time Zone, Max Runs and Exclude Dates sit in a **Time Range**
  disclosure, collapsed on every open, whose summary names every value that is
  not a default: "Starts now · never ends", or for example "From Feb 15, 2027 at
  02:00 · ends Jun 30, 2027 · max 12 runs · 5 excluded dates · UTC". A
  daily-or-coarser schedule runs at its Start Time each day. One-time and
  Selected Dates schedules keep **Time (24-hour)** and **Time Zone** in view.
  The model is unchanged; the server's preview, which the dialog shows, decides
  the first run from the saved start.
  **Include dates (HS2-VM4P2M).** The dialog and Triggers… no longer offer
  **Include Dates** for repeating schedules; the **Selected Dates** repeat covers
  running on specific dates. Existing data is not migrated: the model, HTTP API,
  CLI and engine still accept and honor `include_dates`, so no saved schedule
  fires differently. A schedule saved with include dates keeps the field in the
  form, where it can be edited or cleared; clearing it saves the schedule without
  them, and the field stays until the dialog is reopened.
  **Date ranges (HS2-63NPWZ).** **Dates** (Selected Dates) and **Exclude
  Dates** accept single dates and inclusive ranges, separated by commas or
  spaces: `2027-01-05, 2027-02-01 - 2027-02-14`. The form also accepts `/`,
  `..` or a dash between the two dates, saves each range as the ISO 8601
  interval `2027-02-01/2027-02-14`, and shows it back as `start - end`. The
  model, API and engine store the items as written and expand them through
  one shared parser, so the CLI accepts the same items. A range that ends
  before it starts is refused by name, and one list may cover at most
  7,320 days (twenty years, the occurrence scan's reach). Include dates stay
  single dates.
  **Several days of the month (HS2-GRZ1MD).** With **On** set to Day of
  Month, the Monthly and Yearly **Days** field takes days and inclusive
  ranges separated by commas: `1, 3-5` runs on the 1st, 3rd, 4th and 5th (of
  the chosen month, for Yearly). A bad item is named under the field, and
  the preview shows no runs until it is fixed. A listed day a month lacks is
  skipped, as a single 31 always was. The model stores
  `{"kind": "day_of_month", "days": [1, 3, 4, 5]}`; one day keeps the
  older `{"day": 15}` form so earlier hosts still read it. The host's
  `parse_day_list` gives the CLI the same syntax. Yearly still takes one
  month. The saved cadence shows that calendar month in every viewer time zone
  (HS2-ECNDXG).
  **Weekly days (HS2-22PBR7).** A weekly schedule runs on any set of weekdays,
  chosen with seven checkboxes under **Weekdays** in the dialog and in Triggers….
  With none checked the group asks for at least one day, the preview shows no
  runs, and the server refuses to save ("weekly requires weekdays").
  **Every resets with the kind (HS2-1PRBET).** Each kind measures **Every** in its
  own unit, so changing **Repeats** to another kind resets Every to that kind's
  default: 15 for minutes and 1 for hours, days, weeks, months and years. Choosing
  Every Few Minutes and then Daily gives every day, not every 15 days.
  Re-selecting the same kind keeps the person's value inside its bounds.

  **Sub-day repeats (HS2-29V4ZG).** `minutely` repeats every 5 to 1440 minutes and
  `hourly` every 1 to 8760 hours (HS2-REAA6X: 37 or 1000 hours work, and a year
  keeps the next three runs inside the host's twenty-year search). Occurrences lie
  on the local wall-clock grid that starts at the start date and time
  (`local_time`, shown as **Start Time**) and continues across midnight and days, so
  a step across a daylight-saving change keeps its local time. The end date is
  inclusive. `count` counts grid occurrences from the first one. An include date
  adds that date's grid slots, even before the start; on an interval over a day a
  date may hold none. An exclude date drops every slot on its date. The
  five-minute floor bounds a runaway schedule to 288 evaluations a day, matches
  common cron-service floors, and leaves time for an AI session to work; the
  dialog states it under **Every**. A sub-day occurrence's identity is its local
  date and time: history entries add `occurrence_time`, the record adds
  `last_processed_time`, and its ticket tag is
  `hs2-occurrence:<command-id>:<YYYY-MM-DD>t<HHmm>`. Date-only kinds keep their
  original fields, tags, and stored shape. A repeated daylight-saving slot runs
  once, at its first instant. A slot in a skipped hour runs at the first valid
  minute after the gap, unless the next slot falls at or before that instant
  and covers it. The overlap policy is the existing one: an open ticket from the
  same command, including a ticket an AI session is still working, records
  `skipped_open_ticket`. Consecutive skips against the same open ticket record
  one history entry. Slots missed while the host was offline coalesce into the
  latest due slot, so the host runs once on return. Saving a sub-day schedule
  starts after the current local minute and never backfills earlier slots. A
  record written through `hotsheet-cli settings set command_schedules` without a
  cursor starts the same way. The scheduler wakes at the next slot's instant.
  The HTTP API, `settings set` and `hotsheet-cli commands schedule`
  (HS2-ZYWCKS, `docs/04-core-server-cli.md`) share one validator. For **Create Ticket Only**, the host leaves
  that ticket queued. For **Auto-Start in a New AI Session**, it creates a distinct
  client-owned session for the occurrence. For **Reuse or Start an AI Session**, it
  uses an idle session in the same checkout and ticket source when its provider,
  model, effort, and permission mode are compatible. Otherwise it starts a new
  one (HS2-MB3BQE). The command's explicit provider, or the saved project default
  when the command inherits it, goes first. The host then checks the configured
  Backup AI Providers in order. Command model and effort overrides belong to
  the preferred provider. Each backup uses its own model, effort, and permission
  settings. The host records the provider that accepted in the same manual
  run or scheduled occurrence (HS2-3WZT3W).
  A scheduled occurrence retires a connection it created when its turn ends,
  including failed or uncertain completion, releasing its launch shim and temporary
  MCP config while the host stays alive (HS2-N7G94F). Saved provider session metadata
  remains resumable. A reused user connection and a manually started command keep
  their existing reusable lifetime. Failed preparation/handoff removes only a newly
  created idle connection; it never interrupts another turn to clean up.
  A schedule's action is an optional override (HS2-17Y2EC). **Use Command Default**,
  the default for a new schedule, stores no action and follows the command's current
  action; a command without one runs as **Create Ticket Only**, since schedules never
  sent the idle-session signal. A schedule saved before HS2-17Y2EC always stored an
  action, so it loads as that explicit override and behaves exactly as before. The host
  resolves the action per occurrence and before each delivery retry; the schedule view
  reports it as `effective_action`.
  Before either auto-start handoff, the host claims the exact recorded ticket under
  the selected session worker identity. A claim held by another worker leaves the
  ticket pending without spending a retry. A retryable handoff or confirmed turn failure
  uses the same qualified ticket for up to two retries, at least one minute after the first
  failure and five minutes after the second. The occurrence keeps its failure count and
  next eligible attempt across restart. A known invalid tool configuration or unsupported
  capability stops automatic delivery immediately. The scheduler records the first retry
  and terminal failure on that ticket and leaves it open for deliberate recovery
  (HS2-NAB1DA). Before sending a turn, the host durably records that
  dispatch has begun. It records successful provider completion separately from handoff
  acceptance. If a restart or a lost turn connection leaves completion unconfirmed, it becomes
  `delivery_uncertain` on the same qualified occurrence ticket; the scheduler does not
  send it again. A person or agent inspects that ticket and the provider session before
  resuming work (HS2-NR0VRF). The schedule editor is tracked by HS2-17663F.
  Choosing Schedule before the project's schedules have loaded waits for that read, so a
  command with a saved schedule never opens as a blank new one (HS2-D81J9F).
  **Shell and program schedules (HS2-8J7ZRF).** The maintainer chose on 2026-12-31:
  every command kind can be scheduled. **Schedule…** appears for shell and program
  commands too. Their **Action** offers **Run Command** (what **Use Command Default**
  resolves to, stored as `run_command`) and **Create Ticket Only**; the AI session
  actions are not offered, and the host, the CLI and the server-less save refuse them
  for these kinds ("a shell or program schedule runs the command or creates its ticket
  only"). An AI command refuses Run Command. If a command's kind changes under an
  override that no longer suits it, the schedule keeps its history, runs nothing and is
  listed as unavailable until it is saved again. Each occurrence creates the same Up
  Next ticket and honors the same open-ticket skip. For **Run Command**, the host then
  claims that exact ticket under `hotsheet-command-scheduler-<ticket id>` before
  anything runs (a claim another worker holds leaves the occurrence pending), durably
  records that dispatch began, and starts the command as a background
  `project-command` Job linked to the qualified ticket (`docs/33-jobs.md`). A shell
  command runs through the host's shell exactly as the direct runner does (`$SHELL
-lc`, `cmd.exe /D /S /C` on Windows), never in a terminal and never interactively;
  sidebar clicks still open a terminal. The occurrence records the Job id as `job_id`;
  the Job keeps the output and exit status and writes its result note on the ticket.
  The claim lease is renewed while the Job runs. **Saving the schedule is the
  confirmation:** while the schedule runs the command, the dialog shows the command's
  confirmation message under **Saving Confirms Scheduled Runs**, and scheduled runs
  never ask again. A successful run completes the ticket and releases the claim. A
  failed, cancelled or lost run releases the claim, leaves the ticket open with a
  "Scheduled command failed" note, and records `delivery_failed` (stage
  `accepted_turn`, reason `command_failed`, `command_cancelled` or `command_lost`)
  without automatic retries, so the open ticket skips later occurrences until someone
  completes or closes it. A failure before the run (for example an unavailable ticket
  source or a stopping host) uses the AI scheduler's bounded retries. On restart, a run
  whose Job finished while the host was down settles from the Job record; any other
  interrupted run becomes `delivery_uncertain`, releases its claim, notes the ticket and
  never reruns automatically (HS2-NR0VRF's rule).
  A failed delivery records its stage in manual AI command history or the scheduled
  occurrence. The stage distinguishes preparation, a failed accepted turn, and an
  unconfirmed turn. For a typed provider limit, the history and ticket note record
  the limit category and any verified provider reset time. Ticket notes and delivery
  diagnostics omit provider output. The reset is diagnostic and does not set retry
  timing (HS2-TB7WHR).
  **Scheduled commands in the sidebar (HS2-MA31ZN).** An AI command with an active
  schedule (saved and not paused) is hidden from the project sidebar by default, since
  its schedule runs it. Its **Edit Command** dialog has a **Show in sidebar while
  scheduled** switch, stored per command as `show_when_scheduled: true` (absent when
  off, and settable headlessly with `hotsheet-cli settings set commands`). The option
  lives on the command rather than in project settings so each scheduled command can
  choose. A paused schedule never runs, so its command shows like any other. Clicking a
  kept scheduled command behaves once, now, exactly like an unscheduled click: it runs
  the command's own action (or the legacy click when it has none), creates the ticket
  immediately with only the `hs2-command` tag, and leaves the schedule, its next runs,
  and its history unchanged. The schedule's action override and open-ticket skip apply
  only to scheduled occurrences.
  **Shared commands keep per-machine schedules (HS2-SAFSHN).** The maintainer decided on
  2026-12-22 that sharing a scheduled command shares **the command only; each machine
  opts into its own schedule**. A command in the project's committed
  `.hotsheet2/settings.json` can be scheduled from the dialog, the HTTP API or
  `hotsheet-cli commands schedule`, and the schedule is written only to this machine's
  `settings.local.json`. Another machine that pulls the command sees it unscheduled until
  someone there schedules it. Pausing or deleting a schedule changes only that machine.
  Each machine evaluates missed runs and time zones for its own schedule under the rules
  above, so a teammate's machine being offline changes nothing elsewhere, and no
  single-runner rule exists. When two machines opt into the same shared command against
  one ticket store, the occurrence tag and the open-ticket guard give one ticket per
  occurrence. A machine that evaluates an occurrence another machine already finished
  reuses that ticket. It starts no session (`ticket_inactive`) and writes nothing to the
  ticket. This replaces the 2026-11-25 rule that a scheduled command cannot be shared.
  The **Share with project** action itself is HS2-8SNGHH.
  **Auto-cleanup of command tickets (HS2-27C161).** Each AI command has an
  **Auto-Cleanup** choice in its editor, stored as `cleanup`: **None** (the default,
  stored as an absent field), **Archive**, or **Delete**. It applies to every ticket
  carrying the command's `hs2-command:<command-id>` tag, whether a click or a schedule
  created it, but only once cleanup is on: the settings writer stamps the command's
  `cleanup_since` (RFC 3339) when **Auto-Cleanup** changes from None to Archive or
  Delete, on every save path (the Edit Command dialog, `hotsheet-cli settings set
commands`, and the server's command saves). Switching between Archive and Delete keeps
  the stamp; switching back to None removes it, so turning cleanup on again restamps. A
  stamp sent by a client is ignored, and the command revision used for editor conflicts
  leaves it out. A command stored with cleanup on but no stamp is stamped with the time
  of its first read and the stamp is persisted. A ticket is cleaned up as soon as it
  reaches **Completed** or **Verified**, whichever comes first, provided that its
  completion time (or, without one, its verification time) is at or after
  `cleanup_since`; a ticket completed earlier, or with a missing or unparseable time,
  is never cleaned up. Cleanup does not wait for verification because
  AI command tickets are rarely verified by a person, and an agent's completion note
  stays readable in Archive or Trash. **Archive** sets the status to Archive.
  **Delete** moves the ticket to Trash through the existing restorable delete (status
  Deleted; GitHub, GitLab, and Jira Trash use their provider markers), so the normal
  Trash retention purges it later and **Restore** brings it back before then; it is
  never a permanent delete. Cleanup appends a system note (actor
  `hotsheet-command-cleanup`, headline "Command auto-cleanup") naming what it did. A
  ticket carrying that note is never cleaned up again, so a ticket restored from Trash
  or moved out of Archive stays where the person put it. The host applies cleanup
  without polling, on three event paths: a hosted Markdown store's change bus (server,
  MCP, and headless CLI writes that the store watcher reports); a status write to an
  external provider through the server, whose response is then the cleaned-up ticket;
  and, each time the host runs the command (an explicit action or a scheduled
  occurrence), a sweep of up to 25 of the command's completed tickets that no event
  reached, such as an issue closed in GitHub itself. All three paths apply the same
  `cleanup_since` rule, so the sweep never touches tickets the command completed before
  cleanup was turned on. A provider that refuses the status
  change keeps the ticket and logs a warning; the next run tries again. Headless callers
  set the field with `hotsheet-cli settings set commands`; the settings writer rejects
  any other value.
  Run transitions use the shared WebSocket/
  long-poll event channel and never introduce client interval polling. Press-and-hold
  remains reserved for output/history. A context or overflow menu will provide “Run in
  new terminal” for shell commands (HS2-NT3F3Q).
  The Hot Sheet 2 repository itself ships a committed **Quality** group in its shared
  `.hotsheet2/settings.json` (HS2-11285R): **Reqs ↔ Code**, **Check Code Hygiene**,
  **Analyze Code Quality**, and **Everything**. Each is an `ai` command whose prompt runs a
  project skill (`check-requirements-against-code`, `check-code-hygiene`,
  `analyze-code-quality` in `.claude/skills/`, mirrored for Codex in `.agents/skills/`) across
  the CLI, server, core crates, web client, and migrator; **Everything** runs the three in
  order and files follow-up tickets. Shared definitions show until a project saves its own
  machine-local `commands` list, which then takes precedence. Headlessly the same definitions
  are read with `hotsheet-cli settings get commands`, and the skills run directly in any AI
  terminal.

- **Project settings navigation.** Entering Settings replaces the ticket-oriented
  project sidebar with a persistent category navigator, following the HS1 settings-tab
  pattern. The navigator groups the project-scoped categories under a **Project Settings**
  heading and the device-local categories under an **App Settings** heading (HS2-QT6PGR).
  Below the project categories, outside the category navigation landmark, a **Close Project…**
  command runs the project tab close flow for the selected project: the same running
  terminals and AI chats confirmation, Keep Running and Stop & Close choices, and teardown
  (HS2-C7GMQN). It is there for phones, whose project picker has no tab close button; it
  shows at every width. It closes the project in this window only. Forgetting a registered
  project is App Settings → Projects below, or headless `hotsheet-cli checkout remove`.
  General, Ticket sources, Ticket groups, Commands, Lifecycle, Permissions, and Development workflow each
  render as a separate workspace so unrelated controls do not become one long settings page.
  The project-scoped **General** category comes first and holds **Project Type**
  (Software or Orchestration) with its hint in a separate section. A 24 px gap precedes
  the remaining General settings, whose groups stay 16 px apart (HS2-72DW74).
  **Time Zone** (HS2-SZF152) is a select of `UTC` and every
  zone, labeled with the zone name and its current offset, holding the shared `time_zone` every
  due date ends in ([38](38-milestones.md) §38.3). A choice saves at once; a refused zone restores
  the saved one with the server's reason under the control, and a hand-edited unknown name shows
  as UTC with its diagnostic. An open General view follows effective time-zone changes from other clients,
  the standalone CLI, or Git through the checkout change feed (HS2-S39PG2). **Hide Verified column**
  remains in General. For an Orchestration project, **Orchestration** follows it
  with the projects it orchestrates (a tree: a project with several sites is a group of its
  home site and other sites, open until a person closes it, remembered per browser;
  HS2-M1T6KN), + Add Project, each project's detail in the inspector
  and the limits-only policy; it is absent for a Software project (HS2-W27N1D, see
  [26-orchestration-projects.md](26-orchestration-projects.md) §26.27).
  **Project Settings → Ticket groups** lists every group of the project, including empty ones, in the
  shared white settings list, with a New group pill on the project tab row. Rows multi-select; the
  selection's View tickets, Rename…, Merge into…, and Delete group… (or, for several groups, Merge
  Groups… and Delete Groups…) open from a right-click, the keyboard menu key, and the workspace
  toolbar's "…" (HS2-GXKX1Q, HS2-BR75V8, HS2-CK4088, HS2-D66S3D, HS2-4RBNTY;
  [35-ticket-groups.md](35-ticket-groups.md) §35.5.1). While legacy group names remain, a notice
  above the rows offers Migrate Groups…, after a confirmation (HS2-9MDX5N).
  **Project Settings → Automation**, after Milestones, lists the built-in Group new tickets rule
  (moved from General) and the project's own automation rules, each a switch with a "…" menu, with
  New Rule… in the heading and the Edit Automation Rule dialog (HS2-Q60S9A;
  [39-automation-rules.md](39-automation-rules.md) §39.4).
  Ticket sources are never global (HS2-SM9PM8, see
  [16-external-sync-interface.md](16-external-sync-interface.md#project-owned-sources-machine-wide-accounts-hs2-sm9pm8)).
  **Project Settings → Ticket sources** shows only the sources this project owns, with its
  own default (HS2-3SCH1K). Source rows select like any settings list (HS2-PWVG2Q, HS2-JK2XD0):
  click, Cmd/Ctrl-click and Shift-click select; double-click, or **Edit…** in the selection menu
  that right-click, Shift+F10 or the menu key and the workspace toolbar's "…" open, opens a
  source's edit/view dialog, including a default Git source's. **Remove from This Project…** in
  that menu opens an external source's dialog at its removal confirmation; both act on one
  source, so several selected sources see them disabled. A removed source leaves the selection. External source dialogs provide details, this project's default,
  **Disable / Enable**, and a visual icon color grid that previews the mark on subtly
  tinted tiles. The Git dialog shows its name and location for reference, offers the
  same color grid, and can remove the source from this project after confirmation.
  The Git dialog lets users replace a moved or renamed ticket repository
  path; Save location validates the destination, updates every linked project, and shows
  an actionable error when the selected folder is not a Hot Sheet store (HS2-8BG4W9).
  A legacy link whose old identity was never recorded requires an unchecked-by-default
  review choice in that dialog. After recovery, Ticket sources keeps an **Unverified recovery**
  marker and explains that continuity with the former repository could not be proved
  (HS2-RAQSX7, HS2-RQXJQV). This also applies when the location is unchanged,
  because another repository could have replaced the original at that path. A known
  identity mismatch cannot use this override. Project metadata and Ticket sources remain
  available in both cases. An unrecorded legacy identity displays **Review required**;
  a known mismatch displays **Identity mismatch** with instructions to restore the original
  store or remove and add the replacement. Settings inspect identity metadata without
  hosting or reading replacement tickets. Checkout ticket reads and new-ticket actions
  remain unavailable until the link is repaired (HS2-AGC4ZT).
  A missing or unreadable Git store is labeled **Store unavailable**. Its editor
  explains restoration or removal and keeps the remove action available; the
  unverified-legacy review choice is hidden while the store cannot be verified
  (HS2-N4X1WG).
  The Git dialog also edits the store's **Ticket Prefix** below Location (HS2-8QJ6W3). It
  saves when the field loses focus or on Enter, never while typing; an unchanged value
  writes nothing, and a prefix that is not 2 to 16 letters or digits starting with a letter
  is refused inline without a request. The change applies to tickets created afterwards:
  existing tickets keep their slugs. A source without its own name is listed as
  "<PREFIX> git tickets", so that name follows the new prefix. The field is hidden while
  the store is unavailable or its identity mismatches.
  Icon color belongs to the project and defaults to Gray (`#6b7280`); there is no
  Transparent source-color option (HS2-XKEHAK, HS2-H1FZNV).
  The trailing **Remove from this project** action opens the connection editor at an
  inline confirmation; a source shared with another project (attached
  headlessly) says "Also used by …". There is no list of other projects' connections.
  Source marks align with each row's name line, including local Git sources with a
  second locator line.
  A warning banner appears when two sources from the same provider share an icon color.
  Ticket cards show the source mark directly after the type icon only when their project
  has multiple linked ticket sources. Git and GitHub use their filled data-source logo
  exports, with the selected color on the mark itself.
  Column cards vertically center the compact source mark with the type icon and ticket number. The inspector
  toolbar shows it wholly inside the toolbar with a tight gap beside the ticket
  number, including in the terminal rail. For an opt-in Jira write-behind source,
  supported field edits show a
  provisional pending count on the ticket row. The workspace inspector and ticket reader show queued,
  sending, rate-limited, attention, confirmed, and discarded operations; it offers
  retry or discard when no write is in flight. The local field value remains
  visible until Jira confirms it or the user discards it. Each queued edit keeps
  one time-sortable operation ID across transport retries; an expired ID is a
  terminal conflict and never starts another Jira write (HS2-QA1VEF). On phones,
  tapping the ticket opens these controls on the reader's Info tab (HS2-BYAVFD).
  When adding a provider source, **Use as this project's default ticket source** starts
  checked only if the project has no default source. The user can change that choice before
  connecting; editing a source shows whether that source is the current default (HS2-VM6YG9).
  **App Settings → Accounts** lists the machine-wide sign-ins with each one's sources and
  the projects using them, and offers **Sign out** only for a sign-in no source uses. An
  unlinked source shows its connection ID and an inline-confirmed **Remove connection** action;
  this deletes only that orphaned connection and keeps the sign-in available for reuse or
  separate sign-out (HS2-G0E8ZS). A refused ticket source or account action (connect,
  update, change default, color or prefix, move the Git store, enable, disable, remove, start
  GitHub sign-in, sign out, or remove an unused connection) is announced in one toast naming the
  action and its reason, and the panel keeps the reason inline; validation and read failures
  stay inline only (HS2-M4P3QM). When
  adding a GitHub source, the setup form first offers the GitHub accounts already signed in
  on this computer; choosing one lists that account's repositories so the project picks its
  own repository without signing in again. Each GitHub row names the signed-in login and host;
  an older sign-in without a saved login has its username fetched automatically whenever the
  account list shows it: the client asks the server to read only that credential, ask GitHub for
  its login, and save it for subsequent listings (HS2-1D350D). There is no **Show username**
  action, in the setup form or App Settings → Accounts; each account is looked up at most once
  per app session, and until a lookup succeeds the row shows a short credential suffix
  (HS2-NRTH1N). Adding a GitLab or Jira source likewise lists that
  provider's signed-in accounts above the form (HS2-F5HNJN). Choosing one, which marks it
  pressed with a check, prefills the credential reference, the Jira account email
  (`identity`), and the self-managed GitLab API base or Jira site (`base_url`). Each project
  still enters its own project path or key, and prefilled values stay editable. The choice
  is a lifecycle signal (`providerAccountChoice`) cleared when the dialog opens, the kind
  changes, or the user goes back. Editing a source never offers accounts.
  A category's group states what its controls affect (HS2-S1184P). `SETTINGS_STORAGE` in
  `components/settings-navigation.tsx` declares each control's storage, and
  `settings-storage-scope.test.ts` resolves it through the project bridge, so a setting
  filed under the wrong group fails the build:

  | Group   | Category             | Stored in                                                                                                                                                                                                                                                                                                                           | Scope                             |
  | ------- | -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------- |
  | Project | General              | `/checkouts/{id}/orchestration/project-type` (`project_type`, `Scope::Shared`), `/checkouts/{id}/time-zone-settings` (`time_zone`, `Scope::Shared` only, HS2-SZF152), `/checkouts/{id}/ticket-creation-settings` (`auto_group_new_tickets`, `Scope::Shared`, HS2-FN018Q), `localStorage hotsheet.project.{id}.hide-verified-column` | this project, committed / browser |
  | Project | Orchestration        | `/checkouts/{id}/orchestration/{targets,projects,policy}` (`.hotsheet2/orchestration*.json`, bindings)                                                                                                                                                                                                                              | this project, committed           |
  | Project | Ticket sources       | `/checkouts/{id}/providers`, `/provider-connections`, `/sources/{connection}`, `/default-source`                                                                                                                                                                                                                                    | this project, machine             |
  | Project | AI tools             | `/checkouts/{id}/ai-settings` (`ai.defaults`, project `settings.local.json`)                                                                                                                                                                                                                                                        | this project, machine             |
  | Project | Commands             | `/checkouts/{id}/commands`, `/command-groups` (`Scope::Local`)                                                                                                                                                                                                                                                                      | this project, machine             |
  | Project | Lifecycle            | `/checkouts/{id}/trash-settings` (`Scope::Shared`)                                                                                                                                                                                                                                                                                  | this project, committed           |
  | Project | Terminals            | `/checkouts/{id}/terminal-settings` (`Scope::Local`)                                                                                                                                                                                                                                                                                | this project, machine             |
  | Project | Permissions          | `/checkouts/{id}/permission-automation` (`Scope::Local`)                                                                                                                                                                                                                                                                            | this project, machine             |
  | Project | Development strategy | `/checkouts/{id}/development-strategy` (`development_strategy`, `Scope::Shared`)                                                                                                                                                                                                                                                    | this project, committed           |
  | App     | General              | `localStorage hotsheet.theme` (HS2-EFTHS6), `localStorage hotsheet.show-loading-activity`                                                                                                                                                                                                                                           | every project, browser            |
  | App     | Accounts             | `/accounts` (credential names from `providers.json` + `keys.json`)                                                                                                                                                                                                                                                                  | every project, machine            |
  | App     | Terminal memory      | `/terminal-limits` (`terminal.*` limits, `Scope::Global`, §6.7.8)                                                                                                                                                                                                                                                                   | every project, machine            |
  | App     | Notifications        | `/notification-config`, `/notifiers`, `/notification-deliveries` (`notifications.json`, docs/32 §32.9.1)                                                                                                                                                                                                                            | every project, machine            |
  | App     | Devices              | `/remote-auth/owner` (the server's remote-auth catalog, docs/04 §4.6.1)                                                                                                                                                                                                                                                             | this host, machine                |
  | App     | Projects             | `/checkouts` (the machine checkout registry, `HOTSHEET_HOME/checkouts.json`; docs/04 §4.4)                                                                                                                                                                                                                                          | this host, machine                |
  | App     | Keyboard             | `localStorage hotsheet.keyboard-shortcuts`                                                                                                                                                                                                                                                                                          | every project, browser            |

  **Scope chip (HS2-8D5S9E, HS2-BDW1BN concept A).** `components/setting-scope-control.tsx` is
  the per-setting scope line for the effective-first settings UI. It shows:

  - a chip naming the scope that supplies the value: Shared with project, Only on `<machine>`,
    All projects on `<machine>`, This browser, or Built-in default. A value from a wider scope
    than the setting's default reads `From …`.
  - a Kerf `PopupMenu` opened by the chip, offering one group of radio choices for the scopes the
    setting's registry entry allows (docs/04 §4.7.1, HS2-H6F4BV). Each choice names where its
    scope is stored. The explicit current scope has a checkmark. An inherited or built-in
    value leaves all choices unchecked until a scope is chosen.
  - for an overridden value, `Overrides <wider scope> (<value>)` and an inline Reset.

  `setting-scopes.ts` holds the pure model:

  - Moving to a wider scope writes there and removes the narrower source.
  - Moving to a narrower scope keeps the wider value, which then serves as the override's
    fallback.
  - Reset removes the source, so the next wider value or the built-in default applies.

  `wireSettingScopeControls` routes the menu and Reset to a view's move and reset handlers.

  **In the settings views.** Chips appear in these views:

  - **Project › General:** Time Zone shows Shared only. Hide Verified column shows This browser (HS2-KGAA88).
  - **Project › Automation:** the built-in Group new tickets rule shows its chip (HS2-Q60S9A).
  - **Project › Lifecycle:** Trash retention shows its chip (HS2-KGAA88).
  - **Project › Terminals (HS2-BDW1BN):** Use my global shell history shows its chip under the
    switch. It offers Only on `<machine>` (the default) and All projects on `<machine>`, never
    Shared, because shell history is personal. A value for every project applies to a project
    without its own, and newly created terminals use it.
  - **Project › Permissions (HS2-BDW1BN):** the automatic decision shows Only on `<machine>`
    under its note, the one scope it allows. Reset returns it to the built-in Off and updates
    the visible popup's countdown and other windows at once.
  - **Project › Ticket guidance (HS2-6HNKGA):** see below. Each entry shows its own source
    chip without a menu, because the scope is chosen in the edit dialog.
  - **App › General:** Theme and Show loading activity each show a fixed This browser badge
    below the hint (HS2-1RS1S4). These browser preferences retain their existing controls and
    storage. Theme still synchronizes the desktop window's appearance.

  How they behave:

  - `features/setting-scope-settings.ts` reads provenance when a view opens.
  - An edit writes to the row's current scope, or its default scope when unset, through the
    registry route. A local override therefore stays an override when you change it.
  - Choosing a scope from a Built-in default chip stores the built-in value the control shows
    (the provenance's `built_in`, HS2-BDW1BN).
  - A move or Reset re-reads the affected view.
  - Any write to Shared with project shows the toast "Saved to Shared with project. Teammates
    get it after you commit and push." (approved: toast after a shared write).

  **Project Settings › Ticket guidance (HS2-6HNKGA).** The core `auto_context` setting
  (docs/05) has its own Project Settings entry, Design v1 choice B. The page shows:

  - **Category Guidance:** the project's six ticket categories, in their usual order (choice
    A). The built-in design categories, such as concept, revision, and asset, are hidden
    unless a scope configures one.
  - **Tag Guidance:** every configured tag, in alphabetical order.

  Each Kerf `ListActionRow` shows:

  - the guidance an AI tool receives;
  - a chip naming its source: Built-in, Shared with project, Only on `<machine>`, or All
    projects on `<machine>`;
  - Off when empty text turns it off;
  - `Overrides <scope>` when a wider scope also sets it.

  Opening the row opens Edit Guidance…. Its "…" menu adds three actions:

  - **Turn Off for This Project.** Interim decision: it writes empty text to the row's own
    Shared or Only-on-machine scope, and otherwise to Shared. It never writes the machine-wide
    scope.
  - **Reset to `<wider scope>`** or **Reset to Built-in.**
  - **Delete….** Only a tag with nothing wider shows it, and it asks for confirmation.

  **Add Tag Guidance…** sits in the settings heading's action slot.

  The Edit Guidance and Add Tag Guidance dialog has these fields:

  - **Tag**, when adding. A tag that already has guidance is refused case-insensitively, and
    the refusal names where that entry lives.
  - **Guidance:** multi-line text.
  - **Save To:** the three scopes. It starts at the row's own scope, or at Shared with
    project.
  - The read-only built-in guidance that the text replaces.

  The dialog writes only on Save Guidance or Add Guidance (choice A; HS2-RE1PS6). Typing
  updates the draft through Kerf `commitDelay`, never the server. Each action re-reads the
  setting first and plans its per-scope array writes from that read
  (`ticket-guidance.ts`). Moving an entry to a wider scope removes it from the narrower one,
  as the scope chip's move does. A Shared write shows the shared-write toast.
  - A server without the registry routes leaves the server-backed controls on their feature
    routes. Browser-only preferences can show their fixed badge without the registry.

  The other views (AI tools, Development workflow, and the app-level machine-wide settings),
  whose keys must first be admitted to the registry with their side effects audited, are
  tracked separately (HS2-X7M2S5). Until Kerf fields take a label accessory
  (KF-CTDQ42), the chip sits on its own line under a control's hint. The UX demo
  (`setting-scope-control`) shows every state.

  The settings workspace and ticket-source setup flow are component-owned surfaces:
  `components/settings-workspace.tsx`, `ticket-sources-settings.tsx`,
  `ticket-source-setup-dialog.tsx`, and `provider-setup-form.tsx` own their markup.
  The Git source editor explains designated-root publication through the enclosing
  repository’s normal branch workflow after reviewing the entire outgoing history.
  It describes independent standalone backup and local merge-driver registration on
  relinking (HS2-X76TFB).
  `SettingsWorkspace` uses Kerf `List` for its centered, inset page column; it needs no
  application stylesheet. `RepositorySetup` uses the compact Kerf page column, with
  app CSS only for its branded icon disc (HS2-0ZF0KS). The application root retains
  reactive signals, API mutations, and delegated event wiring and passes typed render
  data into those surfaces (HS2-HTB5RR).
  **Project Settings → Development workflow** (labelled Development strategy before HS2-NJZ495;
  the category id stays `development-strategy`) reads and writes the same versioned shared
  project policy as the CLI (HS2-NBDXPW, docs/34). It describes the built-ins and keeps the
  page compact (HS2-XKRY3K). A named Custom strategy is created or edited in its own dialog,
  opened by choosing **New Custom…** or by **Edit Custom Strategy…** beside a one-line
  summary of the selected custom (integration, local verification, minimum tier, and its
  release train when it has one). For a CI Staged custom strategy the dialog adds a
  **Release Train** checkbox and, once checked, **Scheduled Departures** (HS2-15VJSS).
  Scheduled departures use the same recurrence fields as a command schedule, including
  the start time and time zone. A new schedule defaults to weekdays at 17:00 in the
  viewer's zone. Saving writes `release_train: {}` for a command-only train or its
  `schedule`, at policy version 3. Unchecking the train, or leaving CI Staged
  integration, removes it and returns to version 2 when no other strategy has a train.
  An unedited train is written back exactly as it was read. The client names a bad
  local time, a missing time zone or an empty weekday set before saving; the server
  validates the schedule too. The dialog
  validates through the server's mandatory gates and keeps an invalid draft visible with its
  refusal. Save runs the same strategy save, including the allowance confirmation below, and
  closes only on success. Cancel, Escape or the close button restore the draft from before
  the dialog opened. A Saved policy summary shows what the saved
  project policy resolves to: selection and source, local verification, integration,
  connected CI, red-CI handling, and the green-main goal. There is no hypothetical
  session or ticket override preview in the GUI (HS2-MN0MXT); the GET route's optional
  `session` and `ticket` parameters remain for headless use (docs/34). The current project's green-main cadence and last green promotion come
  from the Workers event stream while this category is visible. Switching projects resets
  the stream, so no previous project's status can leak into the new one. No fixed-interval
  network request is used. A selection whose integration mode the project has not allowed
  (Steady Main and Risk Guided run CI Staged; a Custom profile may run Batch or CI Staged)
  shows a warning banner that names the mode and its effect, and a required reason field;
  the save button reads **Allow and Save…**. Saving re-reads the integration policy, so an
  allowance made or withdrawn elsewhere is honored, then asks in the app's confirmation
  dialog. Confirming records the reason through `PUT /checkouts/{id}/integration-strategies`
  (the same validation as `coordination strategy-allow`, default unchanged) and then saves
  the strategy; Cancel or a missing reason writes nothing, a refused allowance writes no
  strategy, and a strategy save that fails after the allowance says the mode is now allowed
  so saving again saves directly (HS2-N0KNHK).
  Below the Saved policy, an **Integration policy** section edits the same policy as
  `coordination strategy-allow`, `strategy-disallow` and `strategy-default` (HS2-NJZ495,
  HS2-SVD5WA). Serial, Batch, CI Staged and PR Review (HS2-SHA5NM) are fixed rows showing **Project default**,
  **Allowed** (with its reason, staging branch and circuit breaker in the description),
  **Always allowed** (Serial when it is not the default), **Not allowed** or **Not
  implemented**. Each row's "…" menu holds only the commands that apply: **Allow…** opens a
  dialog with a required reason, an optional staging branch (CI Staged only) and optional
  red-batch and red-minute circuit-breaker limits (not for PR Review, which has no circuit
  breaker); **Make Default** changes only the default
  and needs the mode to be allowed; **Withdraw…** asks first and is never offered for the
  default. Every write sends the read revision, so a change saved elsewhere is refused, said
  in place and re-read; a successful change toasts. Withdrawing records no reason, because the
  policy has no field for one.
  The workspace toolbar (or the mobile page header) titles the selected settings category, so
  settings pages never repeat that title as an in-page heading (HS2-FV538C, HS2-QEQ1YB,
  HS2-MF9D1K). The mobile page header belongs to the header area and sits on its default
  (white) surface, not the sunken work area (HS2-YKB7HS). Settings page copy keeps Kerf `Text` item geometry (not `flush`), so descriptions,
  help text, and footnotes share one text edge with field labels, inline group headers, command
  row grips, shortcut row text, and account card icons (HS2-N2ZG5N, HS2-1711Z5, HS2-4JXTS8,
  HS2-1JSPX7, HS2-V8YYXA).
  The remaining extracted project-open, terminal-rename, and notification-inspector
  surfaces likewise own their stylesheets. `style.css` is reserved for document/app-shell,
  operation-driven loading placement and shared pagination rules; a source test enforces that boundary
  so component selectors cannot drift back into the global sheet (HS2-JH0112).
  Root loading follows the active operation through a neutral Kerf `StateBanner` and
  labeled `LoadingSpinner`; application failures use a dismissible danger `StateBanner`.
  Short confirmations use Kerf's overlay `toast()` (`kerfjs/overlay`, HS2-E4F1WM), with Hot Sheet
  owning the lifetime and replacement/dismissal state so an older hide cannot clear a newer message
  (HS2-KEHG7H). Every toast stays up for its message's reading time: 300 ms a word, never
  less than 2.5 seconds or more than 20 seconds. The rule is central, so no call opts in; a
  caller may still pass an explicit lifetime, or a persistent one that stays until dismissed
  or replaced (HS2-PC7VRA). One toast shows at a time in Kerf's bottom-centered region. Its
  content is Kerf's StateBanner-only toast: the message as the banner's title and one icon-only
  Close button (`clients/web/src/app-toast.tsx`). Late presentation and hide results are guarded
  against replacement, expiration and disposal (HS2-QHH1ZP).
  While a toast shows over the media gallery, it rises above the measured top of the gallery
  footer (also as the footer changes height when markup finishes), so it never covers the zoom
  or markup toolbars at wide or phone widths (HS2-DSW9TY). With no gallery open, it instead rises
  above the collapsed terminal drawer's round restore button and follows that button through
  window resizes, so the button never covers the toast's first words (HS2-T90WCZ). Both set
  Kerf's public `--kui-overlay-toast-offset-block-end` on the document root while a toast shows
  and remove it after (KF-9NQ3Q6, `clients/web/src/toast-clearance.ts`).
  Toasts stay dismissible over modal surfaces (HS2-M2G31B): a modal `<dialog>` makes everything
  outside it inert, so while a toast shows Kerf hosts its region in the topmost open modal dialog,
  in the top layer, where its Close button can be focused and clicked. A toast already up when a
  modal opens moves into it and is lifted above the gallery footer; when the modal closes the
  region returns to the page (KF-9NQ3Q6).
  The primary project and terminal layouts follow the same ownership boundary:
  `components/workspace-composition-surfaces.tsx` owns the ticket workspace, terminal ticket
  rail, and terminal-operations panel compositions (the shell renders the operations sidebar
  through `terminalOperationsSurfacePanel`, HS2-FY0D9M), and one sibling module per surface owns the
  sidebar (`sidebar-surface.tsx`), global terminal/statistics workspace
  (`global-workspace-surface.tsx`), and project terminal drawer
  (`project-terminal-drawer-surface.tsx`, `unavailable-terminal-drawer.tsx`) compositions
  (HS2-MYCPKZ). `main.tsx` derives typed props from application
  state and retains effects and event handling, but no longer owns those surfaces' render
  branches (HS2-KB7ZA4). Their constituent production components remain the cataloged
  review units, so the component catalog does not duplicate internal composition wrappers.
  Reader layers and app-level transient surfaces use the parallel
  `components/*-surface.tsx` boundary: `reader-overlay-surfaces.tsx` owns the reader stack, and
  one module per adapter (`reader-layer-surface.tsx`, `permission-popup-surface.tsx`,
  `ai-conversation-surface.tsx`, `repository-status-surface.tsx`, `change-evidence-surface.tsx`,
  `ticket-context-menu-surface.tsx`, `attachment-context-menu-surface.tsx`, `gallery-surface.tsx`,
  `command-dialog-surface.tsx`, `connection-details-surface.tsx`, `compatibility-banner-surface.tsx`,
  `app-tab-menu-surface.tsx`, `not-working-surface.tsx`; HS2-MYCPKZ) owns the permission, AI
  conversation, repository/evidence, ticket/attachment menu, gallery, command, connection,
  compatibility, app-tab, and not-working render adapters while
  `main.tsx` derives their typed models and retains lifecycle/event wiring (HS2-BMASD4).
  Those adapters are catalog-exempt because they compose production components whose
  standalone and in-context states already have catalog coverage.
  Together with the setup/settings extraction, these boundaries complete the inline
  component migration tracked by HS2-VBRC6A: `main.tsx` contains application-state
  derivation and event/effect wiring, while exported PascalCase UI components live under
  `components/` with their ownership tests and catalog accounting.

- **Remote devices (App Settings → Devices, HS2-DXM0YN).** The category lists this host's
  pairing requests and paired browsers (`components/remote-devices-settings.tsx`). The workspace
  toolbar supplies the single level-one Devices heading at every width (HS2-W214FK). Rows are a
  selectable settings list (HS2-6348BN, HS2-JK2XD0): click, Cmd/Ctrl-click and Shift-click
  select, a Shift range runs across the Pairing Requests, Paired Devices and Certificates
  sections, and no row has its own "…". Right-click, Shift+F10 or the context-menu key on a row,
  and the workspace toolbar's "…" ("More Actions for Selected Devices"), open one selection menu
  (`components/remote-devices-settings-menu.tsx`). For one row it holds that row's commands: a
  request offers Approve Read-Write, Approve Read-Only and Reject; a device offers Renew, its read
  role (Make Read-Only or Allow Changes), Administrator, Host Access and Revoke; a certificate
  offers its commands below. For several rows it holds batch verbs for each kind selected, one
  group per kind: Approve N Requests Read-Write or Read-Only and Reject N Requests, Renew N
  Devices and Revoke N Devices, Renew Host Certificate, and Renew N Certificates and Revoke N
  Certificates. Role changes, grant toggles and Download Renewal… stay one-row commands. A batch
  sends one change per row, keeps going past a refusal, and shows one toast naming the refusals;
  the long poll then shows the new list, and rows that leave it leave the selection. The
  selection belongs to the app, not to the open project. Every caller
  that may open the category may change Host Access, an administrator without it included
  (HS2-KTHQE5). The caller's own row is marked This Device. The request row shows the request id so
  the owner can compare it with the id on the requesting browser. While the category shows,
  `features/remote-devices.ts` keeps one long poll on `/__hotsheet/remote-auth/owner/changes`
  (cursor replay, 1 s to 30 s failure backoff, no fixed interval) and stops when it hides. A
  host in local browser mode is the trusted owner. On a remote-mode host a session without
  the admin grant sees the category with "Administrator access required." and never loads the
  list. The bridge and server re-check the grants on every request, and an open page follows
  them without a reload (HS2-A3TDNH): the server pushes an anonymous `browser_grants` change
  event when a device's grants change, a device is revoked, every device is revoked, or a
  session signs out, and `features/browser-grants.ts` then re-reads `/remote-auth/me` once
  (coalescing events that land during the read). Every change-stream resync (first connect,
  reconnect, overflow) re-reads it too, as does the first failure of each failing stream streak,
  even one that never connected (HS2-F7FARH), and a Devices read refused with 401 or 403. A 401
  means the session itself ended (expired, revoked or unknown): it drops every grant and the
  page reloads once into its renewal or pairing screen (HS2-4B0KSD, HS2-NTCH1J). The grants are a signal in `client-origin.ts`, so host-only controls,
  the Open Project flow, and this category (which starts or refuses its long poll on every
  grant change) update in place. Nothing polls on a timer. A refused device action announces
  its failure once through the app toast and keeps the reason in Devices through later list
  updates. A list read failure has its own in-panel reason (HS2-KT2ZKK).
  An admin or host page learns about a new pairing request without opening the category
  (HS2-BZHMEV). The server pushes `pairing_requests`, only to device managers, when a request
  arrives or is approved or rejected; `features/pairing-requests.ts` then re-reads
  `/remote-auth/owner` once (coalesced like the grants) and on every change-stream resync, and
  the open category's own long poll feeds it too. Requests still waiting for approval are
  counted on the Settings view-mode choice (the same count badge as Notifications, with "N
  pairing requests waiting" in its name and in the overflow menu's Show Settings item) and on
  the Devices category row (a Kerf `Badge` in its trailing slot), which leads to the requests.
  The workspace toolbar's "+ Add Device…" pill ("Device…" when compact, HS2-6348BN) opens a
  dialog (HS2-KQ8NEP). It stays disabled, with the reason as its tooltip, while the list loads,
  without administrator access, for a session without Host Access, on a host that serves no
  client certificates, and while an enrollment starts; the Certificates header shows Enrollment
  Active while a link is live. The dialog takes a device name, read-only or read-write access and a signed host address. Create Link
  opens a separate 10-minute HTTPS enrollment. The dialog shows the QR, copyable link, CA fingerprint and
  generated passphrase. The phone establishes CA trust separately, scans the QR and downloads the `.p12`
  once. A cursor-backed state update removes the link after redemption while keeping its passphrase until
  Done. An unused link can be cancelled from the dialog. No credential appears in the shared list.
  A request that arrives after the first read also raises a transient notice naming the
  device and the route ("Open Settings → Devices to approve or reject it"), except while
  Devices is showing; the badges stay as its record. A local display timer drops a request
  when it expires and issues no request. A page that may not manage devices reads nothing and
  shows no count; losing the admin grant clears it, and gaining it reads again. A host without
  remote authentication (503) stops resync reads until a pairing event arrives. The pairing screen proposes a device name from the
  user agent and low-entropy client hints (`device-name.ts`), such as "Safari on iPhone" or
  "Chrome on macOS"; the person may edit it.

- **Registered projects (App Settings → Projects, HS2-R806FZ).** The category lists every
  project registered with Hot Sheet on this computer, sorted by name, each with its folder
  path (`components/registered-projects-settings.tsx`). A folder that is deleted or on a
  volume that is not mounted shows a Folder Missing badge and a folder-x icon; the remote
  project picker hides such projects instead (HS2-HFP3HM). Rows are a selectable settings
  list (HS2-622N6C, HS2-JK2XD0): click, Cmd/Ctrl-click and Shift-click select, and no row has
  its own "…". Right-click, Shift+F10 or the context-menu key on a row, and the workspace
  toolbar's "…" ("More Actions for Selected Projects"), open the selection menu. It holds
  Remove from Hot Sheet, or Remove N Projects from Hot Sheet for several. The selection
  belongs to the app, not to the open project, and a reload drops removed projects from it.
  Removing unregisters each project through the server's `DELETE /checkouts/{id}` workflow
  (docs/04 §4.4, HS2-X4RZ73), one at a time, and never deletes files or ticket stores. The
  app toast announces the outcome once when the host responds (HS2-SWDSPZ); for several
  projects it counts them and names any refusal. The server's refusal reason, such as a project being open in a
  window, also stays above the list until the next removal. List read errors appear inline
  separately from the action's outcome. `features/registered-projects.ts` loads the list from the
  host-only bridge route `GET /__hotsheet/registered-projects` each time the category opens
  and after each removal (`DELETE /__hotsheet/registered-projects/{id}`); nothing polls. Both
  routes need the local grant on a remote-mode host. The headless equivalents are
  `hotsheet-cli checkout list`, `checkout remove`, and `checkout prune` (HS2-HM0Y6X).

- **Keyboard shortcuts (App Settings).** The App Settings → Keyboard category is a complete,
  grouped reference of every documented client keyboard shortcut (HS2-QT6PGR). The global
  command chords (open search, undo, redo) plus the app-level ticket clipboard (copy, cut,
  paste) and select-all are rebindable: record a new chord, reset one to its default, or reset
  all, with conflict warnings when two editable shortcuts collide. A **Views & panels** group
  adds rebindable chords to toggle the left sidebar (⌘/Ctrl+B), right sidebar/inspector
  (⌘/Ctrl+⌥+⇧+B), and bottom terminal drawer (⌘/Ctrl+J); switch the workspace to the list
  (⌘/Ctrl+⇧+L), column (⌘/Ctrl+⇧+B), notifications (⌘/Ctrl+⇧+M), and settings (⌘/Ctrl+⌥+S)
  views; minimize the open ticket reader or new-ticket composer, or restore the minimized one
  (⌘/Ctrl+⌥+⇧+M, since ⌘M is the OS window's minimize and ⌘⇧M is the notifications view;
  HS2-Q8WF64, HS2-3JR0ZH); and toggle the
  all-project terminal grid (⌘/Ctrl+⇧+G) or stats dashboard (⌘/Ctrl+⇧+D) against the last
  selected project. A **New ticket** chord (a bare `c`, in the
  spirit of GitHub/Linear "create") opens the composer, and **Navigation & tabs** adds
  previous/next cycling for the project tabs (⌘/Ctrl+⌥+⇧+←/→) and drawer tabs
  (⌘/Ctrl+⌥+⇧+↑/↓). Defaults follow VS Code where it has an equivalent except when
  Safari reserves the chord: HS2-Q1BH0V moved the inspector, settings, and tab-cycling defaults
  away from Safari's bookmark editor, application settings, and browser tab/tab-group commands.
  Every shortcut remains rebindable, and the bare
  `c` (like other non-modifier chords) never fires while a text field is focused (HS2-9SHYWD).
  Option/Alt chords match the physical letter or digit: macOS Option composes the reported key
  (⌘⌥S arrives as `ß`, ⌘⌥⇧B as `ı`), so when Alt is held and the key is not a plain letter or
  digit, matching and recording fall back to `KeyboardEvent.code`; without Alt the printed key
  stays authoritative for non-QWERTY layouts (HS2-F0BT8E).
  The settings surface follows Kerf's spacing rhythm: 24px between major groups, 16px
  between peer regions, 8px within rows and controls, and 4px inside tight metadata clusters
  (HS2-4Y6SM9).
  Overrides are stored
  device-locally and resolved through the shared registry (`matchesShortcut`) at the central
  keydown dispatcher, the ticket clipboard policy, and ticket-row selection, so a rebinding takes
  effect immediately (HS2-9PR10F). Recording preserves physical Control separately from
  Command on Apple, and Meta separately from Control elsewhere, including chords that hold
  both along with Shift or Alt. Modifier-only presses keep recording; Escape or Cancel leaves
  the previous binding unchanged. Matching and conflict warnings compare the exact physical
  modifiers on the current platform, while existing primary-modifier bindings retain their
  platform mapping. Control is shown as ⌃ on Apple and Ctrl elsewhere (HS2-835BZD).
  While a modal dialog is open the central keydown dispatcher
  suppresses these background app shortcuts — search focus, ticket undo/redo, and the ticket
  clipboard — so, for example, Cmd-K cannot focus the workspace search from inside a dialog; they
  resume once no modal remains, and the modal keeps its own text-field editing and shortcuts
  (HS2-FW4PYZ). Fixed ARIA structural affordances — list-arrow navigation, tab
  navigation, media-gallery keys, control activation, and dismissal — remain non-rebindable
  **System** entries, since rebinding ARIA navigation would break screen-reader and platform
  expectations. Chords display platform-correctly (⌘ on Apple, Ctrl elsewhere). The
  selected category names the shared compact toolbar heading; the workspace does not repeat that
  heading, and the right region uses the same divider-free empty inspector placeholder
  as Notifications. Entering Settings preserves the ticket selection for returning to
  list/board, but that retained selection never changes the Settings placeholder semantics.
  The selected category, unsaved command-editor draft, selection, and validation result belong to
  the active project rather than the shared shell: a newly opened project starts on Ticket
  sources, while returning to another project restores that project's category and draft.
  Project activation refreshes the visible settings data and ignores late provider responses
  from a project that is no longer selected.
  Lifecycle exposes the shared Trash retention period as a positive whole-day field, shows
  the 30-day default, explains that git history remains available after cleanup, and saves
  through the checkout-scoped core settings API. Edits stay a per-project draft until the
  inline **Apply now** button beside the field applies them; applying purges any Trash ticket
  the new window already covers. While a draft differs, a debounced
  `GET /checkouts/{id}/trash/purge-preview?days=N` hint says how many Trash tickets would be
  purged (HS2-KPD942). Leaving Lifecycle (settings category, view mode, or project tab) or the
  page with an unapplied draft is held behind a dialog that applies or reverts it, then
  continues; dismissing the dialog stays on Lifecycle with the draft (HS2-F55956). A refused
  Apply shows a toast and retains the reason beside the field or in the open leave dialog.
  Loading and read failures stay inline (HS2-FPJ3TC). Command
  settings autosave silently on success like ticket editing; their status line only carries
  validation or save errors (HS2-MTBMH8). The same holds for every autosaving settings control
  and in-place save (HS2-GHA1D3): AI tool defaults, the terminal shell-history opt-out, and
  attachment group updates and removal show no inline "Saving…" or "Saved" line. Progress
  appears in the global server-busy indicator, whose label names a write as a save (for example
  "Saving AI settings"). Success is silent, or a toast for a completed action, and the status
  line only reports a failure. Explicit submission buttons in dialogs (for example "Saving…" on a
  Save location button while it submits) remain, since they confirm the action the user started.
  Right-sidebar toolbars are divider-free in every state—ticket, loading, multi-selection,
  Settings, and Notifications—so content sections, not the shell toolbar, own separators.
  The ticket inspector uses an 8px horizontal content gutter. Details, Tags, Notes,
  Block ticket, and Add note reuse the shared sidebar `ListHeader`/`ListItem`
  primitives; their text and icons share one inset while section surfaces stay flush
  beneath their headers instead of accumulating another indentation level. Its shell uses
  16px between header/status regions, 8px within status surfaces and outer gutters, and 4px
  for connected title/tab details (HS2-4Y6SM9).

- **Persistent shell splitters.** The project sidebar and ticket inspector are
  independently resizable by pointer or keyboard. Dragging updates only splitter
  geometry until release, then persists the bounded width locally so a reload restores
  the layout without creating broad render churn.

- **Stable scrolling across mutations.** List, board, each board column, and each ticket
  row expose stable Kerf `data-key` identities. Status changes and other ticket mutations
  therefore morph the existing scroll owners instead of replacing them; list position and
  every independent column position survive moves between statuses (apart from the browser's
  normal one-pixel scroll anchoring correction). During the current app session, the main
  workspace also remembers positions separately for every project, mode, and view
  (HS2-PDYXYJ). Switching back restores the list, independent board columns, or terminal
  grid after loading and progressive rendering. A new combination starts at the top;
  changed contents clamp the saved position to the available scroll range. Inspector
  and drawer scrolling remain independent of this workspace memory.
  Scrolling during a pending loading or progressive-render pass takes precedence over
  the older destination for that owner and axis (HS2-Q9Z4KM). Untouched columns and axes
  retain their desired destinations through temporary layout clamping and empty/refill
  transitions. Leaving a scope before loading settles still remembers those user edits;
  later mutation renders or stale restoration callbacks must not reset them.
  Answering a shell permission popup also keeps each board column's position. WebKit can
  reset contained scrollers when it removes the top-layer popup, so the client restores
  only offsets that became zero after that dismissal; a subsequent user scroll wins
  (HS2-0M3DS2).
  If consecutive renders coalesce before the first restore callback, an intervening
  WebKit list reset remains a temporary layout effect rather than a user scroll; the
  latest callback restores the saved destination (HS2-KTXBK2).
  A render must not move a list under the person either. When a scroller's range shrinks
  for a frame without anyone scrolling, the browser clamps its offset. Kerf's morph
  dropping the Workbench's runtime restore clearance (KF-DS79PK) is one such case. The
  client puts the previous offset back as soon as the range regrows within a few frames,
  so a list stays still under a menu that is opening. Wheel, touch, key or pointer input,
  another scroll, a scope change, or an applied scroll-memory restore ends the recovery. A
  range that stays short keeps the clamp (HS2-0267SC).

- **Real local web entry point (initial implementation, HS2-0P1MDG).** `/` renders the
  production AppShell over checkout-scoped server APIs; `/ux-demo` remains the isolated
  development catalog. The project-tab `+` action invokes the host-native code-checkout
  folder chooser immediately and sends a selected folder directly to project open. The
  initial empty-state Open project action retains the roomy 48rem dialog for choosing
  the code checkout. It never asks for a ticket source: existing registered sources,
  a valid `.hotsheet2/store` link, or a conventional sibling store are discovered
  automatically, while a new project enters
  the existing source setup flow. The folder field has a host-native chooser button,
  and Cancel/Escape are controlled by
  durable state so unrelated renders cannot reopen or strand the surface. On open, the
  server conservatively discovers a valid `.hotsheet2/store` link or sibling
  `<checkout>.hs2` git ticket store (the link takes precedence),
  hosts it, and records the many-to-many checkout/store link.
  Retrying a failed project open clears the prior failure immediately. During startup,
  remembered roots are deduplicated and their project-open/metadata requests run concurrently.
  When the remembered active root opens on its first attempt, it is registered and activated
  immediately and the shell is revealed without waiting for the other projects. Each other
  remembered project shows Kerf's named `pending` `TabBarItem` at its remembered position until its open
  succeeds (it then registers at once, replacing the pending tab in place, without waiting for
  slower projects) or fails its bounded retry (it then becomes the usual error tab). The pending tab
  keeps the project name visible (dimmed) as its accessible name, is busy, has close and drag off,
  and carries a decorative spinner (KF-8913PN, HS2-XGSSK1). It stays selectable: choosing it, from
  the tab strip or the mobile project select (labeled "— Opening…"), shows an "Opening <name>…"
  panel reusing the startup restore presentation, and the project is revealed as soon as it
  registers; a failed open shows its error panel instead. Still-opening roots
  stay in the remembered set if it is saved mid-restore (HS2-X74D4B, HS2-2BEJXD). Otherwise failed opens
  receive one bounded parallel retry and successful projects are registered serially in remembered
  order before one project is activated. A project opened from Add project activates when its
  open completes unless the user explicitly selected a project tab while it was opening; that
  choice wins (HS2-YVBGW3). Only the remembered active project loads its ticket list,
  commands, views, and workspace session before the shell is revealed. Other project tabs
  load those resources when selected (including selection after closing the active tab).
  If the remembered active root remains unavailable, its error tab stays selected; if no
  remembered active root matches, the last successful project is selected. A visible
  aggregate terminal workspace still restores its projects' terminal and AI-chat resources.
  Entering Workspace grid or cross-project statistics loads missing inactive ticket summaries
  in the background without activating those projects or loading their commands and views.
  Startup never persists a partial session over a saved draft. Onboarding for an inactive
  restored project waits until activation, and setup/migration dialogs take precedence over
  reopening the saved composer while retaining its draft.
  Remembered **remote** projects (the checkouts this machine's registry lists under
  `hotsheet-cli remote selected-projects`) get their tabs at once, before any remote open and
  alongside the local restore, named exactly as the opened tab will be: `<host> · <last confirmed
checkout name>`, where the host is the machine name the peer last reported on this device (a
  per-device `hotsheet.remote-host-names.v1` cache by binding, written whenever a remote tab is
  open), else the reviewed origin's host, never the pairing label (HS2-GN0WKS; the cache stays in
  browser storage because the registry's strict schema would refuse a new field in older builds),
  and ranked after the local tabs in the registry's saved order, unless the user
  dragged the strip into a mixed order: a drag also saves the combined local-and-remote order
  (`hotsheet.project-tab-order.v1`, local roots and remote project ids), and startup ranks both
  kinds of tab by it, with tabs it does not name after it in the old order (HS2-NRBWGF). A drag
  moves the whole shown strip, opened tabs, still-opening local tabs and remote placeholders alike,
  and re-ranks every tab by its new position, so a reconnecting (or expired or revoked) placeholder
  is dragged like an opened tab, keeps its new place while it waits and across reloads, and opens
  there (HS2-76EZFJ). A loading placeholder is Kerf's `pending` tab, which Kerf keeps undraggable
  (KF-0X86ZV, follow-up `HS2-G3MEYK`). Every host opens
  in parallel; each tab becomes the real project in the same position as soon as its own open
  succeeds, so a slow or unreachable host only keeps its own tab loading (HS2-EJ5K09). A tab whose
  first open is still running is Kerf's named `pending` tab and shows "Opening <name>…". A tab
  whose host did not answer stays as a reconnecting placeholder (WifiOff indicator; the panel
  says the server is not answering and offers **Retry now**). Retries are per host binding with
  exponential backoff from 2 s doubling to a 5-minute cap; each retry first makes one reachability
  probe of the host (`GET /__hotsheet/remotes/:id/checkouts`) and only then reopens that host's
  checkouts, so an idle unreachable host costs one probe per backoff interval however many of its
  projects were selected. Network `online` and window `focus` wake a retry (at most once per
  10 s per host), and selecting the tab retries at once; there is no fixed-interval polling. The
  opened tab takes the selection only when the user is on its placeholder (or nothing is
  selected). No failure ever forgets a selection: only closing the tab forgets it
  (`DELETE /__hotsheet/remotes/:id/projects/:checkout`), and an open that finishes after the
  close is forgotten again. When an open remote project's server stops answering mid-session,
  its tab and loaded tickets stay; once its change stream has been down for 3 s the tab shows
  the disconnected indicator and the workspace a "Reconnecting to <host>" banner, both cleared
  when the stream (which retries on its own bounded backoff) is live again (HS2-WNK73S).
  The selected remote startup placeholder follows credential access on this Mac and on the
  reviewed peer once its ordinary paired connection is available (HS2-286111). A sustained
  Keychain wait names the Mac that needs attention. A refusal offers the existing retry after
  the attempt settles. The status clears when Keychain answers or the placeholder closes.
  Selection changes cancel the old status request. Credential entry stays in macOS.
  Selecting a project tab, and the window's `online` event for every project, wake a stream
  that is backing off: it wakes every channel of the project's server, which retries at once and
  starts its backoff over (docs/40 §40.18). A live channel ignores a wake, so a wake never adds a
  request or timer of its own (HS2-ZTAJ1R).
  A project that remains unavailable stays in the tab bar with a red title and error icon;
  selecting it explains the cause in plain language and offers Retry and Close Tab (HS2-ZKAVZZ).
  Known causes each get their own title, explanation, and primary action: the folder was moved or
  deleted (Project Folder Not Found; Close Tab primary), the path is now a file (Project Path Is Not
  a Folder; Close Tab primary), the folder cannot be read (No Permission to Open Project), the local
  server or bridge is unreachable or a registered server process is not responding (Server
  Unavailable), and the project's ticket repository link names a repository that is gone (Ticket
  Repository Not Found); any other error reads Project Unavailable with Retry primary. The exact
  error, known stale-server process, and remembered root stay available behind a collapsed Technical
  Details disclosure for diagnosis, set start-aligned below the centered actions so its chevron stays
  beside its title when open (HS2-1ZKMS9, Kerf EmptyState `secondaryContent`). The shell never drops a region for a
  selected tab that is not ready (unavailable, a remote project loading or reconnecting, or a
  project still opening): the project sidebar, inspector, workspace toolbar, New Ticket action, and
  terminal drawer keep the user's visibility and sizes, the rails and drawer show an empty state,
  and every project control (view switcher, sort, selection actions, search, More, New Ticket,
  Show Terminal Drawer) stays in place, disabled with the reason as its tooltip; rail toggles and
  an open drawer's Hide action stay live (HS2-H0QGK7). Failed tabs are not draggable. They are
  closable through the tab's close control or context menu. The unavailable tab's menu offers only
  Close Tab because it has no live project to minimize (HS2-TGYKHQ); closing confirms the choice and
  forgets its remembered root without requiring the project to open (HS2-TGYKHQ). Until then,
  every tab-persistence path retains failed roots for the next launch. A remembered root that an
  explicit `hotsheet-cli checkout relocate` moved reopens the checkout at its current root: the
  bridge asks the server's registry (`POST /projects/follow-relocation`) when the remembered folder
  is gone, and the client then remembers the new root, after a startup restore and after Retry
  (HS2-86ES0B). Nothing searches the disk, so a folder moved without telling the registry stays
  unavailable with Retry and Close; run `hotsheet-cli checkout relocate <id> <new root>` (or open
  the new folder and close the stale tab) to recover. Restore failures must never
  leave stale compatibility or connection diagnostics over a different project that reopened successfully.
  A checkout with existing sources opens directly regardless of its default source;
  project setup refresh runs for source-free checkouts too (HS2-TSXSH6). Source-less project setup uses a
  bounded dialog with shared multiline menu items whose title and explanation remain
  inside one selectable row at compact sizes. When opening from the initial dialog it
  waits for that dialog's completed close event, so the two modal surfaces never overlap;
  the direct `+` flow presents setup as soon as project open identifies zero sources.
  Once a source is attached, later close/reopen operations use the persisted checkout
  source link and do not repeat onboarding.
  Forward and backward setup navigation uses the shared stable A/B `ContentTransition`:
  the outgoing and incoming content areas move together for an iOS-style push/pop, while
  crossfade and motion-free replacement remain reusable variants in the UX catalog.
  Multi-screen dialogs use the same in-content chevron `FlowBackButton`; the conversation
  save flow applies these conventions to push from message scope to bundle contents and
  pop back without placing a competing Back action in the dialog footer.
  Vite development, standalone production hosting, and packaged Tauri use the
  same local Node bridge. It discovers or starts one detached bootstrap machine
  server and attaches discovered or explicit project stores through that server's
  multi-store open path. Discovery is health checked and the
  bridge re-supervises after transport failures and terminal-WebSocket reconnects. The first
  `/health` check of each supervision waits up to 3 s, so a busy but healthy server is not
  mistaken for a dead one, while retries keep a 750 ms limit so a hung registered process is
  still reported promptly. An instance (same pid, URL, and start time) verified healthy in the
  last 10 s is reused without another request, so a burst of project opens or reconnects does
  not re-probe; a failed forward forgets that verification before re-supervising (HS2-TANE0V).
  The shared Hono bridge handles
  `POST /__hotsheet/remote/projects/open`, and `GET /__hotsheet/remote/projects/migration-jobs`
  with its registered route validation and access rules (HS2-HPFVMH).
  When an HTTP browser auth forward rejects with the initiating browser request's own
  cancellation, the bridge settles it without logging a server failure. Shared bootstrap
  and independent requests continue, and other forwarding failures use the usual error path
  (HS2-VVEHJ7).
  Startup readiness is the server's own signal, its instance registration plus a healthy
  probe, checked with a 100 ms to 1 s backoff rather than a fixed attempt count. A server that
  holds the store's writer lock but has not registered counts as starting. The wait ends early
  when the launched process exits and no other process holds the lock, and otherwise at 90 s
  for a launched or starting server, or 20 s for an already-registered server that stays
  unhealthy. Each failure names the phase and the elapsed time (HS2-JC8B2Z). Safe
  GET/HEAD requests retry after recovery, while ambiguous writes return an explicit 503
  instead of risking duplicate mutation. Compatible old servers may be upgraded through
  their authenticated quiescence/restart capabilities; the bridge waits for the old
  registration to disappear before starting or joining its replacement. A live but
  health-check-unresponsive local server is not replaced automatically. The project dialog
  explains that active work cannot be verified and offers explicit recovery, which matches
  the registered PID, URL, and start identity before each signal, tries graceful
  termination, then force-stops only the still-matching process before reconnecting. This
  route exists only in the local bridge. When forwarding a local project call,
  the Node process applies the server credential upstream and keeps it out of
  browser state. The packaged macOS app owns and supervises the Node child.
  Creating a ticket selects it and immediately opens and focuses its Details editor so
  the user can continue writing without another pointer action. Creation from Backlog
  sends and persists `status=backlog`; an authoritative refresh therefore keeps the new
  ticket in Backlog instead of moving it into Queue as `not_started`.

  The bridge performs the authenticated compatibility handshake when attaching to a
  discovered server. The client distinguishes compatible skew, client-too-old,
  server-too-old, and unknown metadata. Compatible revision differences do not block use;
  explicit non-intersecting protocol ranges stop before project API use and name the side
  that must be updated. Rollout is always assumed unsynchronized; no client behavior may
  depend on a server or app-store release becoming available simultaneously. Newer
  incompatible ticket diagnostics are presented as “Hot Sheet 2 update required,” never
  as corrupt files (see [19](19-format-compatibility.md)).
  Before graphical Git-store creation, the bridge compares the current CLI's created
  store schema with the server already serving that project. It refuses before creating
  any repository when the detached server is older, explicitly says no repository was
  created, identifies both schema boundaries, and directs the user to finish active work
  before stopping/restarting that project server. The warning is project-scoped: another
  tab connected to a different, current server correctly remains unbadged.
  an old client offers reload/update, while an old server is restarted automatically only
  when both restart and quiescence capabilities are explicitly present; otherwise it is
  surfaced without an unsafe restart action.
  Every compatibility warning's **View details** action opens an accessible build-details
  dialog. It reports the running server application version, build revision, current local
  source revision, host-selected server build, the loaded and served web client bundles
  (HS2-KPJWBK), both protocol ranges, and server start time when the
  authenticated handshake supplied them. Missing values are labeled rather than guessed.
  The dialog uses the same shared divider-free icon/title/subtitle header and borderless
  inset-separator value table as repository status. Every metadata entry is a canonical
  `ValueTableRow`, so shared row semantics, wrapping, and separator geometry apply in production,
  migration, and catalog surfaces. Because this metadata is safely recoverable, the
  native popover is dismissed by clicking outside or pressing Escape and has no redundant
  Close button. Every compatibility and recovery state is represented in `/ux-demo`.
  Recovery guidance distinguishes safe compatible skew, stale local source, old client,
  old server, and unavailable metadata; it never offers automatic restart without the
  same explicit restart plus quiescence capability gate.
  Stale local source alone is not an error (HS2-B84P1S). When the server is compatible and its
  build lags the workspace source, and no client build contradicts the running pair (no client
  revision, or one equal to the server's build), the shell shows an informational, dismissible
  `SourceStaleNoticeBanner` ("Newer local source is available") instead of the alert-toned
  "Different server build is running" banner. Dismissals are shared across project tabs and
  remember the 32 most recent build/source revision pairs (HS2-P54NS2), so switching tabs does
  not re-announce a dismissed difference. A later rebuild or source change is a new pair and
  announces once. Protocol mismatches, unknown compatibility, and a
  server running a build other than the client's keep the alert banner.
  A long-lived page learns when the host serves a newer web client (HS2-KPJWBK). The build stamps
  a client build id into `index.html` as `<meta name="hotsheet-client-build">`: a production
  build hashes its content-hashed script and stylesheet names, so the same source yields the same
  id, and the development server uses one id per process. The page reads the id of the bundle it
  loaded. The host (the production host from its pinned `dist/index.html`, the Vite dev bridge
  from its process id) adds an optional `client_build` field to each channel socket's first
  `welcome` (docs/40 §40.18). A host restart always drops that socket, and each reconnect
  receives a new `welcome`, so the page hears the current build without a timer or a
  visibility request. Older pages ignore the field, and older hosts omit it. When both ids are
  known and differ, the shell shows the informational, dismissible `ClientUpdateNoticeBanner`
  ("A newer version of Hot Sheet is available") with Dismiss and Reload. It never reloads by
  itself. Reload captures every local recovery copy, sends unsaved text edits through the same
  path as page hide, and then reloads. A failed save, such as against a restarted host with no
  project session, still reloads, because the recovery copies restore drafts when their editors
  reopen. Dismissal is global and keyed on the loaded and served pair, so a later host build
  announces again. The connection details dialog shows the loaded and served client bundles
  beside the host-selected server build. A channel socket relayed through the SharedWorker
  carries the same `welcome` to its tab (docs/40 §40.20); the legacy worker's `client-build`
  message (HS2-WHW3M1) was removed with HS2-S17XGB.
  The host keeps each opened project's session only in its process memory, so a restarted host
  answers an open page's project requests with 404 "Project session is not open." while the
  detached server still holds the checkout and its terminals (HS2-6DPA11). The page recovers
  without a reload: when a local project's tickets channel long poll gets that answer (the bridge
  refuses the channel socket of a project it holds no session for), the page reopens the project's root through
  `/__hotsheet/projects/open`, as a reload would. The checkout id is the project's path
  identity, so the tab, its API path, and its terminals stay the same. The stream then retries
  at once, and its resync re-reads the project's collections. One reopen runs at a time per
  project, and the stream's bounded backoff paces retries; nothing polls on a timer. When the
  reopen fails, a toast says "Could not reconnect <project> after the host restarted: <reason>"
  once per lost episode, and later retries continue silently until one succeeds.
  A session-lost reply from a closing socket's pending catch-up starts a fresh handshake
  and rereads the ticket list after the project reopens (HS2-KENQ4F).
  A reopen the host reports as successful wakes the stream only once per lost episode
  (HS2-QKYMNJ): when the stream finds the session lost again before it was live, the reopen was
  futile, so the page shows the same toast once ("The host reopened <root>, but the project
  session is still not open."), does not wake the stream (which would reset its backoff), and
  waits 1 s doubling to 30 s between further reopens while the stream's own backoff paces its
  retries. The stream going live ends the episode, so a later restart recovers at once again.
  Remote-binding tabs (`remote:<binding>:<checkout>`) live in the same in-memory registry and
  recover the same way (HS2-NEABX6): their stream's lost-session answer reopens the checkout
  through the host's reviewed remote open, `POST /__hotsheet/remotes/<binding>/projects/<checkout>/open`,
  which re-runs live discovery with the binding the host keeps and rebuilds the same composite
  id. The page sends no credentials and never opens a remote tab as a local folder. An outage of
  the peer itself is not a lost session; the tab keeps its "Reconnecting" state and backoff. A
  reopen the host refuses (for example a revoked binding) shows the same one toast.
  Every banner in the header slot wraps inside the viewport when several stack, including at
  phone width: the slot is one shrinkable grid track, and the connection alert gives its detail
  its own wrapping line (StateBanner `copyLayout="stacked"`) rather than truncating it beside
  the title (HS2-TM2D7J).
  Ticket-provider connections are not stored in project
  `.hotsheet2/settings.json` or `.hotsheet2/settings.local.json`: those remain
  shared/local preferences. Git sources are
  checkout/store links in the machine registry, while external provider connections are
  non-secret, machine-local records owned by the checkouts that link them, kept in this
  machine's one provider configuration, which the desktop app and the CLI share, and never
  synced through the store (credentials remain keychain references;
  [02](02-ticket-storage.md) §2.11.1, HS2-1M8E9D, HS2-7QPJ05). The real Sources settings view lists active git and external connections
  without embedding setup forms. Its brand "+ Data Source…" pill, in the workspace action zone where
  ticket views put New ticket… (HS2-G9J35B), opens the same dialog used by
  source-less project onboarding: the first screen selects GitHub, GitLab, or Jira (and,
  during initial setup, a standalone Hot Sheet git store), then pushes the provider-specific
  configuration screen within that dialog. Its shared multiline menu rows use intrinsic
  height, so wrapped paths and descriptions retain vertical padding and cannot cross the
  inset separators; shared value-table rows likewise reserve block padding when values wrap.
  The GitHub configuration screen groups sign-in in a Kerf sunken panel, uses shared buttons
  and labeled Kerf TextFields (also used by GitLab and Jira), and places its back action
  inside the dialog content.
  Repository search is a Kerf `Combobox` that filters every reachable repository as the person
  types, keeps a picked suggestion in the field, and still accepts a typed path (HS2-EN1E76;
  `wireProviderSetupComboboxes` wires it in production and the UX demo). The GitHub
  Repository field is that same Combobox before the repository list arrives: it has no
  suggestions while the list loads and gains them when the list arrives, so a path typed
  while the list loads keeps its text, focus, and caret, and that typed path is what the form
  submits (HS2-52BEHN). An open suggestion list remains open and re-filters when the
  repository list arrives (HS2-2055AY, KF-YA45PW). GitLab and Jira keep a plain TextField.
  The default-source checkbox carries its help text below the label. Removal confirmation
  puts its explanation above the footer actions at narrow and wide widths. The UX demo's selector sits inside
  the open modal and previews source choice, sign-in, authorized, editing, removal, busy,
  and remote-backup states (HS2-7FYYN9).
  The GitHub form also offers an optional writable assets repository, folder, and branch for
  issue attachments (HS2-8BAHRJ, HS2-DH55NG). The repository must use `owner/repository`;
  the folder defaults to `hotsheet-attachments` and the branch to `main`. An existing
  configuration appears when editing, and clearing the repository turns attachments off.
  Both the issue and assets repository fields list the signed-in account's reachable
  repositories on creation and edit. Editing preserves the current choices and allows
  manual paths if that account's repository lookup fails (HS2-Y5588D).
  The connection's attachment capability updates after save, so ticket forms accept files
  only while an assets repository is configured.
  Multiple connections of one provider type are
  allowed because connection identity is independent from provider kind. Clicking an
  existing connection row opens that same dialog with its editable non-secret values.
  After creating a standalone git ticket store, the dialog asks for a clone URL and can
  add `origin` plus perform the first push without exposing shell commands. The entered
  URL is saved as `origin` before the push, and a failed push keeps it: the error says it
  was saved, retrying reuses it, and a corrected URL replaces an origin Hot Sheet saved
  (recorded as `hotsheet.backupOrigin` in the store's Git config). A different origin the
  user configured is never replaced (HS2-8SEWHJ). Inline help
  links to [host-specific remote setup guidance](ticket-repository-remotes.md), including
  the distinction between Git hosts and issue-only providers such as Jira.
  Remote failures keep Git's diagnostic text and add specific recovery guidance for an
  existing origin, missing/inaccessible repository, authentication, SSH host trust,
  network/DNS failure, non-empty remote, or missing initial commit. Unknown failures
  retain their operation context and original stderr rather than showing only an exit code.
  The local bridge creates or reopens that store through the same idempotent headless
  `hotsheet bootstrap` workflow available in an ordinary terminal, so checkout linking,
  detected AI-tool skills/MCP setup, and preservation of existing config cannot drift.
  Creation and editing validate identifiers and locators, persist the connection record,
  update its checkout link, and can select it as the default creation target. Credential
  fields accept only an existing keychain reference; secret values are never returned to
  browser JavaScript.

  **HS2-K5E2KF:** Rapid view changes share a trailing 250 ms collection-refresh
  intent. Only the latest pending view starts work; cancelling prevents that
  pending refresh, and a later view can schedule again. The public client
  scheduler contract is `TrailingTask<T>` and `createTrailingTask`; timer
  mechanics are private to that module. The shipped parent keeps an open
  metadata popup stable while a queued refresh waits.

  **HS2-55KMNR:** Flat and paged checkout reads validate the complete row before it
  reaches Live, Queue or Columns. The provider queue observation uses the same complete
  row contract. An explicit `fields=` projection requires the selected fields the server
  always serializes. Optional fields can be absent, including details in compact replies.
  Present values retain the server's nullability and extension fields. Older full rows
  may omit newer flags. Copy-title lookup and structured search narrow the projected
  fields before using them.

  Workspace collection refreshes retain one bounded compact page and expose a visible
  **Load more tickets** cursor continuation below lists and after the final loaded row in its column instead of
  downloading every ticket. Continuation pages append without duplicating overlapping
  provider rows, and the action disappears when the cursor is exhausted. A refresh of a list the user
  already paged (a live change from another writer, or a warm background tab's refresh) reloads every
  row already loaded for that same query, in pages of at most 500, and keeps the continuation cursor
  after them, so appended rows never snap back to the first page (HS2-9DF0DA); a different view or
  sort still starts from page one. SQL aggregate counts keep the
  sidebar and background project tabs authoritative even when most rows are not resident.
  Every initial and continuation request carries the active list/board sort field and direction;
  switching sort or switching between independently sorted list and board modes refreshes the bounded
  page. The server applies that same total order before the page boundary, so a newer or higher-priority
  ticket cannot disappear merely because the browser locally sorted an arbitrary ID-ordered subset
  (HS2-X23ME4). For checkouts with multiple local or hosted-provider sources, the opaque cursor tracks
  every source and the server k-way merges their bounded heads; initial and continuation pages therefore
  remain globally ordered, including recent-first categorical ties (HS2-2BDSRK).
  The aggregate also carries the exact Verified total, allowing Queue columns to derive
  absolute Not Started, Started, Completed, and Verified counts rather than capping their
  headings at the currently loaded page; Backlog and Archive use their absolute aggregates.
  The client validates the counted reply before using those aggregates (HS2-BDE4K9).
  Established totals are unsigned integers. Known newer totals and per-source trend data
  can be absent on older hosts. The client preserves extension fields and protects the
  existing cursor, partial-source and count-free paths.
  The **column (board) view paginates per column** (HS2-8NBGBX): each status column loads more with its
  own status-filtered query and cursor, so a long column (e.g. Completed) never starves a short one and
  every column that has fewer loaded rows than its absolute total offers its own Load more control —
  rather than a single global cursor whose one continuation landed in whichever column happened to hold
  the last loaded row. The loaded rows still live in one flat union, so selection, the inspector,
  mutations, and cross-column drag are unaffected. **Columns also load independently from the start**
  (HS2-HNZZHC): the board never splits one global page across columns. Every status column reads its own
  first visible page of 100 rows in the active sort (only the first request carries counts; the rest pass
  `counts=false`), so a short column shows all of its tickets immediately and never a lone Load more.
  Completed warms one additional 100-row page without displaying it. Its first Load more reveals those
  cached rows; later Load more actions read the next 100 from the server. A refresh (live change, tab reactivation, list↔board
  switch) reloads each column back to its loaded length in one commit, in pages of at most 500, so an
  external change does not reset a column's pagination. Warm project tabs keep their column cursors with
  their rows. Mobile uses the same per-column loading in its paged board layout (HS2-ZYJMDP).
  Cached rows remain visible while a board's column pages rehydrate after a view or project switch;
  a same-query view switch still fetches when those page cursors are missing. This preserves
  first-frame project content and each column's remembered scroll position.
  A bulk status change preserves projected checkout totals while its request is pending. Moving the
  visible Completed page reveals the cached next page in the same optimistic render, without waiting
  for the local Git batch to commit (HS2-KA1VJS). Offscreen board cards defer their layout and paint,
  so displaying the moved and replacement pages together stays within the interaction budget. If no cached rows remain, that column shows
  **Loading…** and refills after the batch commits (HS2-CE1E7J). Archiving the moved batch removes
  those rows from Verified immediately. Rows outside the displayed page do not enter column selection.
  Single-collection Backlog/Archive/Trash boards and search keep the global cursor.
  A column pages an _ordered list_ of statuses, not just one: when the **Hide Verified column** setting
  merges Verified into Completed, that column exhausts its `completed` stream and then continues into
  `verified`, so verified rows beyond the initial global page stay reachable through its own Load more
  and the column can reach its full done total (HS2-F2N4ZN).
  Workspace search delegates to the checkout index rather than filtering Markdown bodies
  in the browser. It therefore matches slug, title, tags, Markdown details, and note text.
  `is:ai-created` matches only tickets with a recorded AI creator that did not act for a
  person (`on_behalf_of: human`, HS2-BZQ5V6). A lone positive term
  filters before bounded pagination; Boolean combinations, including `NOT`, evaluate
  against the complete candidate set so unknown and human creators remain distinguishable
  (HS2-18QFJ5).
  Search is scoped to the selected sidebar view, so Queue, Backlog, and Archive results do
  not bleed into one another. Column mode retains only that selected view's normal columns:
  a Queue search does not append Backlog or Archive columns for results that its scoped
  request cannot contain. Once the selected view's indexed search completes, bounded
  background searches update the other active collections and shared custom-view counts.
  Trash remains outside this live-search fan-out and keeps its canonical collection count.
  Searching from Trash searches only Trash: no other view is searched or counted, so Queue,
  Backlog, Archive, and custom views keep their ordinary totals without the search marker,
  and only the Trash row carries the search marker and search-relative count (HS2-S6TXSW).
  Searching from any view except Trash and Ticket errors also offers **All Tickets** through a
  floating scope toolbar centered at the bottom of the search results (HS2-4J6764). The search
  stays in the selected view by default. Choosing All Tickets searches every collection except
  Trash (`collection=all`), titles the page **All Tickets**, and drops a shared view's own query.
  In Columns mode it shows Backlog, Not Started, Started, Completed, Verified (only while the
  Verified column is enabled), and Archive. The sidebar marks no view as selected and shows each
  view's search-relative count, so those counts add up to the All Tickets results. Choosing the
  view in the toolbar returns to it. The mode lasts only while the search does: clearing the
  search, choosing a sidebar view, or switching projects turns it off, and it is never persisted.
  On phones the page header shows the All Tickets title instead of the view picker.
  The workspace-grid terminal ticket rail shares this search scope. Its list and paged
  columns show All Tickets matches, its title names the scope, and its own scope toolbar
  switches back to the selected view. Notifications do not show the scope toolbar
  (HS2-5WXA6W).
  Count badges in sidebar view rows and board column headers are vertically centered in
  their row or header; their app-owned wrappers are flex boxes, so no inline line box drops
  the badge onto the text baseline (HS2-RA89QG).
  Pending searchable-view counts use a compact spinner;
  settled search-derived counts put a small magnifying-glass marker beside the number inside
  the same badge and remain inside the
  selected item's blue bounds. Moving focus away from an unchanged search preserves those
  settled results and counts without issuing another request. The workspace's Kerf-managed
  collapsible search adopts the project-persisted open signal: its canonical magnifier moves
  focus into the editor, and an empty blur or Escape collapses it without app-owned focusout
  bookkeeping; populated searches and marked suggestion/date/help surfaces remain open. A
  pointer press that blurs the empty search collapses it only after that press's click, so the
  collapsing row cannot shift the project tabs or tickets out from under the pointer and swallow
  the click (HS2-YVBGW3); Kerf's SearchField owns that deferral since 5.0.0-beta.64
  (KF-64W0RN, HS2-Z4VB11).
  Notifications and Settings hide and disable search while active, then restore an open,
  populated editor on returning to a ticket view; its query remains available for editing.
  Select All followed by Backspace or Delete clears ordinary text and filter chips
  without collapsing the focused editor, including repeated empty/refill sequences
  on narrow screens. Focus may still leave normally: a deliberate keyboard handoff
  collapses the empty field, and the search launcher reopens it ready for typing.
  This behavior comes from the published Kerf managed-focus implementation
  rather than an application reopen workaround (HS2-GRAQ2K).
  Clear search also preserves focus across controlled editor replacement before the
  next input task, so immediate typing stays in search even if an animation frame
  has not run. Repeated clear/refill and desktop/mobile crossings retain this behavior;
  a deliberate focus handoff still owns focus, and old Clear work cannot move a newer
  selection. This contract is owned by Kerf (KF-E1DHC6; HS2-NNNFFR).
  Clearing a workspace search restores the selected ticket view from its base query, including
  when the opening list finished while the search was active. The base view gets its own
  page cursor and late search results cannot replace its rows (HS2-0QEXGN).
  When composed inside a toolbar control group, the group retains its border, padding,
  and focus ring in both collapsed and expanded states. The ordinary workspace header
  and workspace-grid ticket rail share that package-owned treatment (HS2-TNSD4K).
  In the workspace header, expanded search stays on the main toolbar row. Below the width
  needed for the rendered project name, controls, and a usable search editor, the selection
  star, sort, view switcher, then title yield. The editor fills the remaining space;
  search stays beside a persistent More menu when controls yield. More includes the same capability-checked
  Up Next toggle and keeps the empty search open while the menu is used (HS2-NZK4KA).
  The fit remeasures when only the title's text changes (switching a search to All Tickets
  or to a long saved-view name), so controls yield before the title ellipsizes (HS2-2RD2M9).
  Typing or clearing a query keeps search filling the available space through reactive rerenders.
  The measured widths live on the stable app root as CSS variables, so Kerf can morph the
  search slot without resetting its width or triggering a style-observer render loop.
  Each keypress leaves the visible field still (HS2-3WQ9A1, HS2-7DHRH4).
  In the workspace grid's ticket rail, the view tabs keep their full-width first row while
  the second row holds sort, selection actions, and search. The closed search trigger sits
  at the right edge. When expanded, search takes the remaining second-row width; selection
  actions and then sort move into More only as space runs out. The view tabs remain visible
  at narrow and wide rail widths (HS2-HH1F6P, HS2-JJ6ZE1).
  A disabled collapsible search renders closed even with a nonempty query. Switching to
  Notifications or Settings collapses the workspace search without clearing its query;
  returning to a ticket view restores that active query (HS2-6ZK9KF).
  Explicit lifecycle expressions and filter chips narrow the
  selected collection. Boolean expressions walk every compact cursor page for that
  collection and resolve each `has:`, `attachment:`, and date term through complete,
  source-qualified indexed membership pages before applying `AND`, `OR`, and `NOT`.
  Committed structured chips keep their place in the expression; quoted attachment
  values stay one term. An unsupported or failed source makes the composed search
  unavailable instead of producing a definitive empty or negated result. Searches
  cancel cleanly when the query changes, so matches after the first 200 rows remain
  discoverable (HS2-DE9CMP).
  Structured duplicate searches send
  `close_reason=duplicate` to the provider before bounded pagination, rather than hoping
  duplicate rows happen to occur in the first unfiltered page. The toolbar's inline search
  handles these expressions in the workspace and ticket rail; the saved-view editor uses
  the same query syntax. The former global overlay and its separate result labels, scope,
  and filter controls have been removed (HS2-0094CQ, HS2-GT58KA).

  Workspace view choices use Kerf `SegmentedControl` with toolbar appearance inside
  the existing toolbar group. List, Columns, Notifications, and Settings retain native
  sequential focus, Enter/Space activation, selected pressed state, and notification
  count labels (the visible badge caps at 99+). Mobile omits Columns without overwriting
  the desktop preference. The explicit rail presentation offers only List and
  Notifications as equal-width rounded segments; the ordinary toolbar uses content-width
  pill segments. Overflow commands retain their existing mode action contract (HS2-F29QAT).

  The workspace and grid-rail selection toolbar uses native group
  buttons and an empty, yellow half-filled, or yellow filled Up Next star for none,
  some, or all selected tickets queued, with matching false/mixed/true pressed state.
  The three stars share the empty state's gray outline; only the yellow inner fill changes
  (HS2-YVH2JT).
  The selected star has no extra colored border; keyboard focus still has a visible ring.
  None/mixed toggles add the eligible selection; all toggles remove it. Completed,
  Verified, other ineligible statuses, empty selections, and provider-disabled
  selections remain disabled. Narrow overflow retains the same star state (HS2-WP15AF).
  Empty ticket collections use the shared `TicketEmptyState` adapter in both list
  and board modes. A project with no tickets invites its first ticket, a populated
  project's empty view names that view, an in-flight search reports that it is still
  searching, and a settled empty search repeats the query and suggests changing it. A custom
  view whose own query has not answered yet shows that view's loading state, never its empty
  "No tickets in …" copy (HS2-79CFD9).
  When every board column is empty, the board renders one board-wide message beneath
  the retained column headings. Individual empty columns remain blank rather than
  repeating per-column placeholders. While the initial ticket collection is unresolved,
  the same list/board content area instead shows a centered animated **Loading tickets**
  state beneath the retained column headings; it never flashes premature empty-project
  copy or duplicates the corner activity indicator. Switching to board during that first
  request preserves the project loading state until the winning request settles.

  Reusable web-client presentation primitives come from the published `@kerfjs/ui`
  package through explicit subpath imports. Hot Sheet owns only domain compositions and
  product behavior: connection-state mapping, ticket-specific empty-state copy,
  menu action metadata, resize action wiring, and tab identity. The shared package owns their generic anatomy and CSS,
  along with toolbars, toolbar text/control groups, page headers, loading indicators,
  and Lucide rendering; the client does not carry local copies of those primitives.
  The web client pins `kerfjs`, `@kerfjs/ui`, `create-kerf-component`, and
  `eslint-plugin-kerfjs` at 5.0.0-beta.163 (HS2-R92ABM). Its Kerf/Web Awesome
  spike pins the same `kerfjs` and `eslint-plugin-kerfjs` version (HS2-SY4GCT).
  Run `npx kerfjs setup --ui --guidance-source ../../AGENTS.md` from `clients/web` to
  review the proposed setup, then add `--write --yes` to apply it. The `kerf-app` and
  `kerf-ui` skills under `clients/web/.claude/skills` import the project's root guidance.
  The `kerf-ui-design-mock` skill is mirrored under `clients/web/.agents/skills`. Setup
  records the conflict resolutions in `clients/web/.kerf-ai-setup.json`. The `keep`
  rules preserve authored scripts, ESLint config, dependency ranges, and catalog paths.
  The `skip` rules omit Kerf's `check` and `kerf:*` scripts and `@typescript-eslint/parser`.
  The web client and the Kerf spike compile with `strict` and `noUncheckedIndexedAccess`
  (HS2-SZ8J5G): product code guards indexed reads, and tests assert them through
  `defined()` in `src/test-defined.ts` instead of non-null assertions.
  The root `.prettierrc.json` owns formatting, so the `prettier.config.mjs` that setup
  proposes is not committed (KF-G54HNG).
  Since beta.124 (KF-JPE38T, `KUI-L303`) the client renders no raw `<form>`: forms are Kerf `Form`, and
  both entry points install `wireForms` so a submission never navigates the page (HS2-GAJSX9).
  The web package's workspace-scoped Kerf UI profile and doctor configuration are gated
  in CI by `npm run ui:doctor`: catalog, TypeScript, Kerf ESLint, and static analysis run
  and any active error, review finding, or warning fails the gate; known Kerf gaps are
  documented doctor suppressions rather than budgets (HS2-6PD4FS). Executable browser
  evaluation stays opt-in and requires an explicitly supplied trusted URL (HS2-HD1SCC).
  The client follows the package's stricter component
  contracts: every shared `Select` supplies exactly one accessible naming mode, and
  `ListHeader` callers render an explicit passive, disclosure, or trailing-action mode
  instead of passing partial optional action props. The browser test runtime is kept at
  the package's Playwright 1.63 peer floor so package and application browser checks use
  one compatible installation. Token-search input state is consumed through beta 22's
  `wireSearchFields.onEdit` callback in both the application and UX catalog rather
  than through a second competing delegated input listener (HS2-HJ585K).
  Managed token search owns clear-action focus across controlled editor replacement:
  clearing chips keeps the current editor open for immediate continued typing, while
  subsequently focusing another control collapses an empty search normally. The app
  no longer queues its own reopen after clear (HS2-M4BNX5).
  App-owned token removal and editing restore the workspace/saved-view caret after
  the current render, before the next input task. Restoration coalesces repeated
  requests and respects newer focus handoffs; delayed animation frames must not
  collapse a replacement selection and duplicate surrounding query text (HS2-PR5TNA).
  Backspace/Delete beside a chip and the clear button keep the editor focused with the
  caret where the chip sat (or at the start of the emptied field), in the workspace and
  saved-view fields alike (HS2-074E0P).

  Shared Kerf layout primitives own common shell geometry. Project, settings,
  notification, and terminal-operations sidebars use `Pane` for their
  header/content/footer structure; settings and notification groups use `ListHeader`
  instead of local heading imitations; and the terminal ticket rail's NavStack view
  Pane keeps the sidebar's normal surface rather than a lowered one (HS2-ZJX00P), with
  an 8px side inset around its list view's groups (HS2-YPYDV7).
  Beta.24's `List` owns vertical row layout in settings and notification navigation,
  command groups, connected provider rows, ticket-note cards, and terminal operations
  summaries. It supplies their gap without adding semantic list roles, padding, or
  another scroll owner:
  named navigation landmarks and existing pane/workspace scrolling remain intact.
  Semantic `ul`/`li` and ticket `listbox` collections retain their native structure.
  Toolbars select physical divider edges through `dividerSides` (empty for none).
  ListItem's upstream 18px icon geometry and managed token-search focus/disposal
  fixes come from the package. The optional StateBanner badge needs no additional
  consumer mapping because existing banners have no separate badge content.
  Product CSS is limited to placement and the tokens those components expose
  (HS2-ZMN977). The web client and spike also pin the beta.24 ESLint plugin,
  retaining the existing recommended rules while adopting its safe, explicit-only
  bundled assistant-configuration update behavior.

  Beta.49 begins the next configuration-first pass (HS2-737H3X). The terminal rename
  form delegates its vertical and action-row geometry to `List` and `Row`, removing its
  component stylesheet. Code Review composes its heading from canonical
  `ToolbarText` entries and its equal evidence columns from the new `Grid` primitive;
  only its application-owned narrow one-column policy remains in CSS. Nested command
  headings select `ListHeader`'s compact density instead of forcing a private height,
  terminal operations uses `ListHeader.inline` instead of overriding header margin and
  padding tokens, and note empty-state insets use the shared physical `sides` contract.
  The package's new `Text`, `Spacer`, Row baseline/inset configuration, Grid, and
  contrast-safe Web Awesome surface/badge contracts are the preferred vocabulary for
  subsequent migrations; product-specific semantics, responsive policy, and
  asymmetric layout remain application-owned.

  Ticket details and notes share one Markdown rendering boundary in the inspector, reader,
  and UX demos. Every link emitted by that renderer opens in a new browser tab and carries
  `noopener noreferrer`; raw HTML remains escaped and unsafe URL protocols remain inert.
  Paragraphs use a full shared spacing step so separate thoughts remain visually distinct
  in both compact inspector notes and the larger reader. Inspector typography is a
  low-specificity default: nested Markdown headings and paragraphs always retain the
  renderer's own spacing regardless of stylesheet evaluation order.
  Long fenced code lines in regular notes and feedback prompts stay inside the ticket
  column and scroll horizontally within their code block at desktop and phone widths.
  Blockquotes follow email-reply semantics: a compact neutral rail, smaller quiet text,
  and inherited heading size de-emphasize quoted context instead of presenting it as a
  literary pull quote.

  Successful action acknowledgements use the shared transient toast and disappear
  without changing the owning surface's layout. Persistent inline status text is
  reserved for work that is still pending, actionable warnings, and failures. This
  applies consistently to diff-tool launches, settings saves, attachment operations,
  and corrupt-ticket recovery actions. Corrupt-ticket rows use the canonical 8px
  within-row rhythm and 16px inline inset, with the warning icon in its own column beside the
  ticket identity and failure message (HS2-SJVM8C); their recovery inspector separates major
  diagnostic/action regions by 24px while retaining 8px within each region.

  The shared left project sidebar presents a centered `M open, N up next` summary
  immediately above Drive. Both counts derive from the existing checkout ticket collection:
  open means exactly Not Started + Started (Backlog is not active work), and Up Next
  additionally requires the Up Next flag. Mutations and long-poll-driven collection refreshes
  update the summary reactively; the summary itself performs no polling or network request.

  Switching to an already-open project is a local projection change, not a loading gate. The
  tab click atomically restores that project's most recent ticket rows, repository summary,
  corrupt-ticket diagnostics, and command state from memory within the next frame, without
  showing the global loading indicator. Resetting the outgoing project's surfaces and restoring
  the incoming project's state, AI configuration, and claim clocks form one reactive transition
  that renders the application once, so the switch stays within the 100 ms interaction budget
  on a slower machine (HS2-1FTH54). `npm run test:performance` enforces that budget as a
  median of warm switches; the parallel suite pins the single render pass (HS2-P1HTNC).
  An authoritative refresh follows in the background,
  but is not started until a task after that first browser paint, so request setup cannot
  delay the cached projection becoming visible. Project activation also resets the progressive
  ticket-row boundary, preventing a previously expanded large project from rebuilding every
  cached row before its first paint. Ticket motion is scoped to the project and view, and a
  queued animation rechecks that live scope before running, so an outgoing project's card
  clones cannot animate over the incoming board or temporarily change tag/card geometry.
  Ticket-detail presentation batches all related editor,
  inspector, duplicate, and code-review state into one reactive transition rather than
  remounting the application once per field.
  Every open project's replay-safe live-update stream also refreshes its cached ticket rows,
  even while another project is selected. Project-tab Up Next counts and live-claim activity
  therefore remain authoritative without activating each tab. Repeated invalidations for one
  project coalesce, distinct projects are retained, open metadata controls defer the batch
  until their popup closes, and a project that becomes active mid-refresh is promoted to the
  complete active-project reconciliation path. Activating a project supersedes every older
  background snapshot for that project, even if the user switches away again before the old
  request settles; this keeps its newly refreshed cached rows, exact navigation counts, and
  completion trend atomic. Closing a tab also invalidates its pending work.
  Project-activation and request generations reject late A→B→A responses, including delayed
  workspace-session draft restoration, so cached immediacy cannot introduce cross-project
  state or stale network writes. Opening a different project crosses this same activation
  boundary before provider or ticket I/O begins, so its sidebar never renders with the prior
  project's counts, completion history, view, or repository state. A first visit with no cache
  uses an empty target projection during the normal loading state. Closing a project evicts its
  rows, page cursor, and exact count summary so reopening cannot flash a stale snapshot.

  **Warm project tabs (HS2-AZZ9TF).** Recently used projects stay _warm_ so frequent tab
  switching is instant. A bounded least-recently-used set (default 8 projects, including the
  active one; `clients/web/src/project-warm-cache.ts`) keeps each warm project's ticket rows,
  page cursor, repository/corrupt/command projection, and AI tool inventory + defaults resident.
  Switching to a warm project:

  - paints entirely from memory, with no ticket loading placeholder;
  - restores its cached AI tool inventory rather than refetching it (only the open Settings → AI
    page forces an authoritative reload). A project whose first AI read has not answered yet
    joins that pending read when it is reactivated rather than issuing another pair, so a slow
    discovery cannot fill the browser's per-origin connection pool across A→B→A switches
    (HS2-XZ3TTH);
  - restores its parked ticket composer and attachment draft after the ticket/session reads,
    while any pending AI inventory refresh continues separately. A held discovery must not
    delay that restoration on A→B→A (HS2-3VR31Y);
  - skips the all-project terminal dashboard reload when that project's terminal group is
    already loaded (terminal create/close still refresh it explicitly);
  - revalidates tickets, commands, shared views, and the single-project settings projection
    _silently_: those requests do not drive the global busy bars or the optional
    loading-activity label, so a warm switch never announces "Loading AI tools", "Preparing
    terminals", or similar.

  Background tab refreshes driven by each project's live change stream are silent too, and load
  the collection of the project's remembered view (not always the queue), so the cached rows are
  the ones it will show. Dense ticket events batch per project: a refresh starts after 180 ms
  without another invalidation, or within 900 ms of the first one in a continuous burst.
  Events received while a read is in flight trigger at most one trailing refresh. Closing a
  project cancels its pending refresh; switching tabs still performs an authoritative
  activation refresh. The project's parked session is restored after that refresh, but a
  ticket the user selects during the refresh keeps its selection (HS2-VDJJEY), as an opened
  composer stays open (HS2-T1F2VT), a chosen section tab stays chosen (HS2-KBM5QK), and a ticket
  view chosen meanwhile is not switched back to the parked view (HS2-123CV9). Each of these
  holds across every restore of one activation: a project the startup reveals while its own
  open is still wiring it is activated twice and restores twice, and a ticket selected between
  the two restores stays selected (HS2-CN0CS7). This bounds full ticket and corrupt-ticket reads while keeping the
  latest state current (HS2-B5SJMJ). Startup stays active-only (see the remembered-project startup rules
  above): a project becomes warm on its first visit, or when a live-refreshed background
  snapshot fits spare warm capacity; that first visit is an ordinary cold load. Activating a
  project beyond the bound evicts the least recently used warm project's resident projection
  (its tab counts and live stream stay); that project's next activation is a normal cold load
  with the loading state. Leaving a cold project before its first load finishes does not cache
  its empty placeholder as a warm projection.

  Drive is a production control, not demo-only state. Its split-button label reflects the
  project's default provider (Project Settings → AI tools, stored per project on this machine,
  HS2-SW5S13; a project without a choice inherits the machine-wide fallback), validated against
  the drivable plugin manifests. That panel lists one Model/Effort pair per installed provider
  under the default-provider Select, so each provider keeps its own default model and effort
  (HS2-EK24KF); the pair sits side by side and stacks below a 416px panel width. A refused save
  keeps the confirmed AI defaults, announces the failure in one toast, and keeps the reason in
  the panel until the next save attempt. A failed read reports its own reason in the panel
  (HS2-EK5W6H). Changing a model
  (here, in a command, a Drive override, or a conversation) keeps the previous effort when the new
  model supports it, else uses the model's first effort (HS2-M0HWPH). The arrow opens
  hierarchical Default/provider/model/effort overrides without a client-owned provider table.
  Project activation starts catalog discovery without blocking the rest of project startup, and the
  server prewarms the catalog in a background task at start so the first client typically finds it
  already discovered rather than paying cold subprocess discovery on its startup path (HS2-MYDN7C /
  HS2-10R4VV); discovery runs on the blocking pool so it never stalls concurrent clients (HS2-S66BZZ). If
  discovery is pending or fails, the arrow reports active discovery or the bounded error and retries
  on its next opening instead of presenting a transient failure as a confirmed empty installation.
  Parent rows rely on the shared menu's single disclosure marker; child provider, model, and
  effort choices use aligned gauge icons whose needles advance from left at low effort to right at
  max effort, plus one highlighted current value with compact
  submenu insets, including at the supported narrow width. The menu floats 8 px above its Drive
  control anchor and separates connected submenu groups by 4 px (HS2-4Y6SM9). Choosing Default,
  provider, model, or effort keeps the menu open so related overrides can be set in sequence;
  its toggle and an outside pointer action dismiss it (HS2-S010QF). Machine defaults, Drive overrides,
  and command overrides keep the catalog as the primary model chooser and place manual entry
  behind an `Other…` action. The machine-default settings surface uses 24 px between major regions,
  16 px between provider/model/effort fields, and 8 px within its empty state (HS2-4Y6SM9);
  the focused entry dialog accepts an exact nonblank id, shows that custom id in the chooser only
  while it remains selected, and forgets it after a catalog selection. Live conversations retain
  their compact editable catalog-backed control. These paths keep detected models convenient
  without preventing an older or otherwise undiscovered model id.
  Drive first uses a message-capable main terminal session for the selected provider in the
  active project, preferring an idle session. It sends `Run the hotsheet skill now.` through
  `POST /connections/{id}/message` and opens that terminal in the drawer. The options menu
  names the session that will receive the instruction. Without an eligible session, Drive
  prepares a stable dedicated connection scoped to that checkout and tool, opens and
  selects its AI-chat tab in the bottom drawer, then sends the `$hotsheet` workflow turn; later
  activations reuse that tab, connection, and retained session. The menu names this existing
  or new Drive chat as the destination. The server resolves the checkout id to its code
  root before preparing the tool—ticket-store paths are never used as the working directory.
  The sidebar derives running
  state from `GET /connections`, refreshes it only from replayable `drive_updated` events,
  and disables a second dedicated Drive activation while that turn is busy; interruption remains in the
  selected chat when the connection advertises it. The Views add action opens a compact
  create dialog for a readable name and any ordinary search expression. The query editor fills
  the dialog content width on desktop and mobile, independently of the collapsed toolbar search. Saved views live in
  the code project's shared settings, appear in both the project sidebar and terminal ticket
  rail, and apply their query through the same inline text/token search pipeline. A view's query
  is an implicit scope, not search-bar content (HS2-50R1YQ): selecting the view shows its tickets
  like any other view and leaves the search bar untouched, and a search-bar query narrows the view
  as `(view query) AND (search-bar query)`. Switching views keeps the search bar's own query, and
  sidebar search counts report that query per view. Their
  `custom:<id>` selection restores per project, follows replayable `views_updated` events,
  and falls back to Queue if a selected shared view is removed. Creating a view rejects empty,
  overlong, or case-insensitively duplicate names and empty or overlong queries before saving.
  Every saved-view row exposes labeled rename and delete actions. Rename keeps the stable view
  identity and search query, including while selected; delete confirms that tickets are not
  affected and returns a deleted active view to Queue. Both mutations preserve shared-setting
  ordering and reject case-insensitive name collisions. The delegated Views add action runs in
  capture phase and rejects events whose composed path belongs to an editable control or open
  dialog. It therefore resolves the original target before another action can synchronously morph
  that node, so submitting AI chat or closing a modal cannot queue a latent Create View dialog.
  Controlled Web Awesome dialogs render `open={state}` plus `data-controlled-open={String(state)}`, and
  one post-render pass (`src/controlled-open.ts`, wrapped around the app and UX-demo `mount`s) sets the
  live `open` property to that state. Since Kerf 5.0.0-beta.51 (KF-900A8V) the morph keeps a live
  custom-element `open` that a re-render omits (so unrelated renders no longer close a user-opened
  popup), which means a controlled dialog would otherwise open but never close. Uncontrolled popups
  carry no marker and keep that protection (HS2-KMDJRH).
  Since Kerf 5.0.0-beta.106 a Kerf `DialogSurface` is itself a native `<dialog>`: the same pass opens
  a marked one with Kerf's `openDialog` (modal, top layer) and closes it with `closeDialog`, never by
  toggling `open`. A user's close request (close button, `data-dialog-close`, Escape, light dismiss)
  arrives as the cancelable `kui-request-close`, whose handler clears the app state in the same turn;
  work that must wait for the exit motion listens for the native `close` event. Kerf `PopupMenu` and
  `Select` are Kerf's own popovers rather than `wa-dropdown`/`wa-select`: a menu's open state is its
  opener's `aria-expanded` and a closing menu fires its panel's `toggle`, both read through Kerf's
  exported `isPopupMenuOpen` and `closedPopupMenuRoot`; runtime code finds Kerf parts only through
  public hooks (`[data-component]` roots, documented ARIA roles, Kerf's `[data-toolbar-zone]`,
  `[data-toolbar-text-title]`, `[data-workbench-panel-content]` and `[data-pane-header]` query hooks,
  app `data-action`s), never private `.kui-*` classes; the allowlist
  `src/kerf-private-selector-policy.test.ts` pins is empty since HS2-HG04S1 (HS2-HJNN9T),
  while a Select is a form-associated `kui-select` (HS2-BH7NZ4).
  Since Kerf 5.0.0-beta.56 (KF-KQWZ8M) the morph likewise leaves a custom element's host `role` and
  `aria-*` alone when a template omits them, so conditional ARIA on a Web Awesome host always renders
  an explicit value (for example `aria-hidden={open ? 'false' : 'true'}`) (HS2-QCSPDH).
  Saved-view opening uses the controlled dialog open state and native name autofocus. No delayed
  application callback may reclaim focus after the user selects the query or reopen a cancelled
  dialog. Create and Edit transitions synchronously project their initial name into the live
  native TextField input property as well as rendered state, so a dirty name from an earlier opening
  cannot survive cancel/reopen or create/rename/create sequences (HS2-ZQNW62). Query token caret
  restoration remains independent of the opening lifecycle.

  Search has one primary surface: the project toolbar. The former global search overlay and
  its separate scope, suggestions, result rows, and saved-view handoff were removed because
  they duplicated the ordinary inline search flow without a distinct navigation role. Exact
  cross-project ticket references continue through the compact link-resolution chooser.
  Page and dialog titles compose a divider-free Kerf Toolbar with extra-large ToolbarText;
  page titles expose a level-one heading and dialog hosts retain their title/summary naming
  relationships. Supporting copy belongs to the application below the toolbar.
  **Minimized ticket readers (HS2-Q8WF64).** A reader's toolbar has a Minimize control (Lucide
  `minus`) beside Close. Minimizing keeps the reader's frame and every draft (its new-note
  composer, a feedback reply in progress, inline replies and choices, edit modes, and its tab) but
  takes it off the modal stack, so nothing is modal while it waits; restoring pushes it back on top
  and makes it modal again. The workspace reader follows the selection, so minimizing it detaches
  it into a frame of its own: its drafts, response purpose, and composer move to that frame, and
  the workspace reader and inspector composer return to rest. Pressing Minimize keeps focus in the
  editor, so an unsent note is kept as a draft rather than finished; pending focus-loss field saves
  commit as they would on any focus change (HS2-RE1PS6), and an edit a save could not commit stays
  in the frame and the ticket draft store. Minimized readers belong to the project tab they were
  minimized from. That tab shows one Kerf `ToolbarControlGroup` button (Lucide `layers-2`) in the
  workspace's floating cluster: inside the terminal drawer's restore corner, before the Terminal
  Drawer button, while the drawer is collapsed, and alone at the work area's bottom-end corner while
  it is open. One minimized ticket restores on click; several show a corner `Badge` count and open a
  `PopupMenu` listing each ticket (category icon, number, the title as a quiet second line, and a
  draft `Badge`: _Unsaved edit_, _Unsent note_, or _Reply in progress_), then **Restore All** and
  **Close All**. A reader row is named by its number; its title, then any draft, is the row's
  accessible description, so focus announces both (Kerf `PopupMenu` item `description` and
  `accessibleDescription`, HS2-E7AR4S). Close All
  asks first (and shows an ellipsis) only when a draft would be lost. Minimizing and restoring
  animate an app-owned stand-in card between the reader and the control for 200 ms; under
  `prefers-reduced-motion` it cross-fades in place. The list survives a reload or restart: each
  record (identity, tab, title, composer and reply drafts) is kept in `localStorage`
  (`hotsheet.minimized-readers.v1`), field drafts stay in the ticket draft store, and restoring a
  reloaded record reads the ticket again and rebuilds its frame. Closing a project tab drops its
  minimized readers. The model is `minimized-readers.ts`, the workflow
  `features/minimized-readers.ts`, the control `components/minimized-tickets-control.tsx`, and the
  motion `reader-minimize-motion.ts`.
  Ticket readers are persistent Web Awesome dialogs opened through the native modal lifecycle,
  so focus is trapped by the platform, Escape closes only the top reader after nested controls,
  backdrop clicks do not dismiss it, and focus returns to the live opener or workspace fallback.
  Delayed initial focus only moves to the active reader's close control while focus remains
  outside that reader. It preserves a response field or other control the person already
  focused, and resolves the current top reader when the callback runs (HS2-XBWGP6).
  Delayed return focus also preserves a newer connected, visible focus owner, such as
  inline search opened by keyboard or a pointer-opened ticket composer (HS2-FRFPA5).
  When focus is absent, on the document root, hidden or disconnected, it still returns
  to the live opener, visible ticket row, inspector control or workspace fallback.
  Ordinary empty-search blur continues to collapse search.
  **Loading reader (HS2-5P2WK0).** Opening a reader from a list row, ticket link, or notification
  waits on a fetch (a link first searches every open project, then reads the ticket). When it is
  still pending after 100 ms, the loading reader opens. It is the reader modal at its own size,
  frontmost in the reader stack, and holds the inspector skeleton's reader presentation: the known
  slug, the reader toolbar's Close, segmented tab placeholders, and Skeleton values, marked
  `aria-busy`. The real reader replaces it when the ticket arrives. A faster open never shows it.
  Close or Escape cancels the open, so a late result opens nothing. An ambiguous link's choice
  dialog, a missing ticket, or a failed read removes it. A phone pushes the ticket's view at once
  and draws it from its list row. A phone link or notification open instead pushes a loading view
  (the inspector skeleton, named by the slug) on the navigation stack after the same 100 ms. Back
  cancels the open, and the reader replaces the loading view at the same depth, so browser history
  takes no extra step (HS2-SJ3CAD). The open state is `ticket-reader-pending.ts`, and the modal is
  `components/ticket-reader-loading.tsx`.
  The client commits the complete reader state before presenting the native dialog, preventing an
  empty modal frame during startup or open transitions; the same render-before-show rule applies to
  the quick-ticket composer. The accessibility host mirrors the visible modal bounds while the
  native shadow dialog alone owns pointer input, allowing a newer top-layer surface to receive it.
  Linked ticket readers keep their own qualified provider identity, provider capabilities,
  and text-edit sessions instead of borrowing the workspace selection. Details, note, and
  blocked-reason drafts autosave independently on focus loss; refresh reconciliation preserves a dirty
  local draft, and closing a reader flushes its pending writes through the owning project's
  checkout before the dialog is allowed to hide and the stack unwinds. Failed flushes veto
  dismissal and preserve the visible reader and its drafts. A title edit belongs to the
  surface that started it: while the reader edits the selected ticket's title, the sidebar
  inspector behind it keeps its static heading, and the reverse (HS2-2M5BBN).

  **Minimized new-ticket composer (HS2-3JR0ZH).** The composer's dialog header has the same
  Minimize control (Lucide `minus`, a Kerf `Button` in the `wa-dialog` `header-actions` slot) beside
  Close, and the minimize chord minimizes it as it does a reader. Minimizing only hides the
  composer: its title, details, category, Up Next or Backlog destination, priority, and staged attachments
  stay in the composer draft and the project session, so nothing is discarded and nothing is
  created. It joins the same Minimized control as one item per project tab, labeled
  _New ticket: <title>_ (or _New ticket: Untitled_) with the launcher's Lucide `plus` icon and an
  _Unsaved ticket_ draft `Badge` when it holds a title, details, or staged files. Restoring it, or
  opening the composer any other way (New ticket…, a dropped file, a follow-up), reopens it with
  the draft intact and takes it off the list; Restore All restores it with the readers, the most
  recently minimized on top; Close All discards its draft and staged files and asks first under
  the same rule as readers. The record (`hotsheet.minimized-composers.v1`) is only a marker with its
  title; the draft returns from the project session after a reload. Closing the project tab drops
  it. The model is `minimized-composer.ts` and the workflow `features/minimized-composer.ts`.

  **Minimized AI prompts (HS2-Y1MACR).** The AI question popup (`HaltedSessionPopup` for a waiting
  question) and the permission popup (`PermissionRequestCard` in its popup presentation) carry the
  reader's Minimize control (Lucide `minus` in a borderless `ToolbarControlGroup`) at the end of the
  `NotificationCard` header, after the project pill and time. Since prompts joined it, the control
  is named **Minimized** everywhere (its group label, menu heading, and "_N_ Minimized" trigger),
  as the maintainer chose.
  - Minimizing never answers, dismisses, or pauses notifications. The prompt leaves the screen and
    joins the Minimized control as _Question · <session>_ (Lucide `message-circle-question`) or
    _Permission · <agent role>: <request>_ (Lucide `shield-question`, the first line of the request,
    shortened), with a _Needs answer_ warning `Badge`. Focus moves to the control.
  - A new prompt still shows while another is minimized (the maintainer's choice). A permission
    request minimizes with its identical group, which stays in Notifications as pending and runs no
    automatic countdown while minimized.
  - Prompts belong to the whole app, as their popups do, so every project tab lists them. Restore
    (or Restore All) shows the prompt again at once. A question that was showing waits behind a
    restored one and shows after it, rather than being lost.
  - Restoring is a request, like a project tab's attention icon (HS2-BM4Y6J): a restored question
    shows even while notifications are paused, but still one prompt at a time, so it waits behind a
    permission popup that is showing. A question revealed from the attention icon leaves the
    Minimized control, and minimizing a revealed question hides it as usual.
  - Close All and closing a project tab leave prompts listed, since they can only be answered;
    Close All omits itself when only prompts are listed, and their badge is not a draft that makes
    it ask. A prompt answered anywhere leaves the control.
  - Minimized questions persist in this browser (`hotsheet.minimized-questions`), since a question
    that has been seen never pops up again on its own. A saved entry outlives a reload that reconciles before the
    terminals' questions load again: like a seen key, an absent one is kept in a bounded tail
    (`HISTORICAL_SEEN_LIMIT`), and the control lists only live questions. A minimized permission request is not stored:
    after a reload it pops up again as a still-pending request.
  - A terminal question belongs to its project, terminal, tool invocation, and server question time
    (HS2-54AT5H). Replaying that exact episode preserves its state. Completing an earlier reply
    leaves a replacement's draft, feedback, and visibility intact. Active questions with older saved
    acknowledgment or minimize records that lack a timestamp may appear once after the update.
  - The kind is `features/minimized-prompts.ts` (kind id `ai-prompt`). It reads minimize state from
    `HaltedSessionInbox.minimize/restore` and `PermissionInbox.minimize/restoreMinimized`, and marks
    its items `keepOnCloseAll`.

  **Minimized dialog kinds (HS2-3JR0ZH).** Readers and the composer each implement
  `MinimizedDialogKind` (`minimized-dialogs.ts`): a kind id; its items for one project tab (id,
  label, optional description shown as the menu row's second line, short label, Lucide icon, draft
  indicator, and minimize time); `restore(ids)`;
  `discard(ids)`, which closes them after the caller confirmed; and `dispose(projectIds)` for
  closed tabs. An item marked `keepOnCloseAll` (AI prompts) is left out of Close All. Each kind owns its records and persistence (`loadMinimizedRecords` /
  `saveMinimizedRecords` with its own versioned key). `features/minimized-dialogs.ts` merges the
  kinds' items per tab oldest first, routes Restore by item id, restores all kinds so the newest
  item ends on top, and asks one Close All question across kinds. To nominate another dialog:
  1. Keep its draft somewhere that survives hiding (signals plus the project session, or its own
     record) and make sure hiding it is not treated as a dismissal that resets the draft.
  2. Add a pure model module with its record, draft check, label, and versioned storage key, using
     `loadMinimizedRecords` / `saveMinimizedRecords`, with sibling tests.
  3. Add a `features/minimized-<dialog>.ts` controller exposing `minimize()` and a
     `MinimizedDialogKind` (ids unique across kinds, such as `<kind>:<id>`); reuse
     `reader-minimize-motion.ts`, `focusMinimizedControl`, and `nextFrames` for motion and focus.
  4. Render a Minimize `Button` with Lucide `minus` beside the dialog's Close, wired through the
     dialog's interaction module, and accept the minimize chord in `interactions/shell-and-global.ts`.
  5. Add the kind to `createMinimizedDialogs({ kinds })` in `app/runtime.tsx`, and remove the item
     whenever the dialog opens by another path.
  6. Cover it with unit tests, an E2E through the real app (minimize, restore, reload, Close All),
     and a `minimized-tickets-control` UX demo state.

  **Minimized items on cross-project pages (HS2-G5AD9Z).** While any open project has a minimized
  item, the Workspace Grid, Cross-Project Stats (and a project's Stats) and Systems show the same
  Minimized control in the same floating bottom-end toolbar as project pages; on the Workspace Grid
  it joins the grid's own floating controls (first, before full screen and zoom), as it joins the
  terminal drawer's restore corner on project pages, so the two never overlap. It lists every open
  project's items, minimized project tabs included (HS2-4Q9DVS): one item is the single restore
  button, named "Restore <item> in <project>"; several open the same menu with one heading per
  project in tab order (the project's name, with its host or path when another open project shares
  it), each project's items oldest first. AI prompts, which every project page lists, appear once
  under their own project; a prompt that names no open project, such as a machine-scope permission
  request (HS2-VA5MGY), appears under **Other**. Choosing a reader or the composer opens its project's
  page (restoring a minimized project tab) and restores it there as if chosen on that page; a prompt
  restores in place. The menu has no Restore All or Close All, since one page cannot show several
  projects' dialogs. A kind declares `scope: 'app'` when every tab lists the same items;
  `minimizedItemsAcrossProjects` in `minimized-dialogs.ts` builds the groups and
  `createMinimizedDialogs({ crossProject, projects, openProject })` routes Restore. Closing a project
  drops its items from every page.

  The MessageSquare action is available before Drive and opens the production
  `AIConversation` resizable bottom sheet after preparing the default tool without sending a workflow turn.
  Project Chat and Drive use different stable connection ids: Chat is a general project
  conversation, while Drive is the explicit `$hotsheet` automation shortcut in the drawer.
  The action carries a Kerf `Badge` with the project's unread AI chat message count, shown as
  `99+` past 99 and folded into its accessible name (`Open Codex Conversation, 3 unread
messages`); the badge itself is hidden from assistive technology (HS2-59CXAC). A conversation's
  read mark is the number of its settled assistant replies the person has seen. A reply that
  settles while that conversation is not visible is unread. A conversation is visible while its
  dialog is open, or while its drawer tab is selected in a shown drawer on the project shell outside
  Settings and Notifications, and only while the page itself is visible (`document.visibilityState`
  tracked through `visibilitychange`): a reply that settles while the window is hidden, minimized,
  or in a background tab stays unread until the person returns (HS2-1ZPD4A). Viewing a conversation reads it, and a conversation seen for the
  first time starts fully read, so restored history is never new. The badge sums every
  conversation the project owns (project Chat, Drive, and drawer AI chats), counted once each, so
  viewing one chat leaves the others' unread replies on the badge. Read marks persist in
  `localStorage` (`hotsheet.ai-conversation-reads.v1`) and are dropped with their conversation
  (`clients/web/src/conversation-unread.ts`).
  Kerf retains one receipt-ordered transcript and composer draft
  per connection; each submit appends a user message and one assistant message whose Markdown
  content grows in place from attributed `turn_event` output. Each submit names its turn with
  a fresh `turn_id` sent with the request; correlated events for any other turn (a delayed Done
  or output from an earlier attempt, or a repeated delivery after completion) are ignored, and a
  reconnect that finds the connection busy with a different turn settles the local one
  (HS2-14X4AF). The assistant result receives its
  transcript position when output first arrives, so activity emitted before a permission pause
  remains above the result that resumes afterward; output already shown before later activity
  keeps its earlier position. Replayed events are deduplicated without changing that order, and
  legacy saved conversations normalize to their previous messages-then-activity presentation
  before a new turn is appended. Until a turn streams its first text, its assistant bubble shows
  a labeled Kerf `LoadingSpinner` ("Awaiting response") rather than an empty bubble, in the
  drawer chat and the conversation dialog (HS2-77KJKR). While a turn runs, a progress pill sits
  above the composer in the drawer and the dialog (HS2-XV1VCR). Its opaque surface keeps
  transcript text beneath the floating footer from showing through (HS2-KSE0DC). It shows a
  Kerf `LoadingSpinner` beside
  "Working · 3m 12s · last activity 8s ago", or "Running Bash · 2m 5s · …" while a tool call is
  open, or "Waiting for permission · …" while a permission request for the chat is pending. The
  timing comes from the server (`turn_started_at_ms`, `last_event_at_ms`, `in_flight_tool` on the
  connection and `at_ms` / `in_flight_tool` on each stream envelope; see
  [13](13-drive-transport-interface.md)); a local render-only clock advances it once a second
  while any connection is busy and issues no network request (`clients/web/src/turn-clock.ts`).
  The line's text and the chat tab and tile summaries are Kerf value holes over that clock and the
  conversation state, so a tick updates only those text nodes, not the app (HS2-AP0W1V,
  `clients/web/src/turn-clock-text.ts`). The stuck banner's title and detail and the conversation
  dialog header's short progress are bound the same way, through Kerf's signal-bound text props
  (KF-DV0HVG, HS2-STQPAD). A tick renders the app only when the progress structure changes: its
  state (for example a turn becoming stuck), whether its start time is known, or whether the stuck
  banner has a detail line. The stuck banner's text stays in whole units because it is a polite
  status, so it changes, and is re-announced, at most once a minute (HS2-2F5K7F).
  "Now" is the project's server clock (HS2-GA5ASE): every stamped stream envelope samples
  `at_ms` against the browser's monotonic clock, the largest anchor seen (the least-delayed
  delivery) estimates the server's time, and it applies only when it differs from the browser
  clock by 30 s or more, so a phone or LAN client whose clock is minutes off times turns
  correctly while same-machine and NTP-synced clients keep their own clock. A replayed or delayed
  event can only make the estimate earlier (later "may be stuck", never earlier), and a local
  turn's send time yields to the first server stamp (`clients/web/src/server-clock.ts`).
  The HTTP `Date` header of each `GET /connections` snapshot is a sample too (HS2-FMZSNY), so
  a reload or a second client during a silent turn is timed on the server's clock before any
  turn event arrives. `Date` has one-second resolution and is stamped before delivery, so it
  errs low like any other sample; a response without a usable `Date` yields no sample, so no
  server version needs a new field.
  After 120 s without a stream event (300 s while a tool call is open) the pill becomes a warning
  `StateBanner`, "No activity for 2m — may be stuck", naming what the turn was doing in whole
  units ("Running Bash · 5m"), with the same Stop action as the toolbar when the drive can be
  interrupted. The pill is not a live region; the stuck banner is a polite status whose title and
  detail change at most once a minute (HS2-2F5K7F). The
  dialog header, the drawer tab summary, and the terminal-grid chat tile show the short form
  ("Running Bash · 2m", "May be stuck · no activity for 2m"). In both presentations the
  transcript clears the floating composer (pill or stuck banner plus a draft of up to six rows) by
  its measured height through Kerf's `--kui-scroll-clearance-block-end` context and a
  `scrollClearance="block-end"` transcript `List`: the dialog's `DialogSurface` floating footer
  publishes it, and the drawer chat measures its composer form
  (`components/embedded-composer-clearance.ts`), so the last message rests above the composer
  instead of behind a fixed reservation (HS2-W0KJVQ). A transcript following its latest message
  stays at its end whenever the drawer's published clearance changes, including the restore after a
  re-render drops it, and whenever the dialog's `DialogSurface` republishes its floating footer
  size, without waiting for an app render (`components/dialog-footer-follow.ts`, HS2-H307VR), so a completed turn's final message and a growing pill or banner never leave
  the end beneath the composer at the default drawer height or across a wide-narrow-wide resize; a
  reader who scrolled back is never moved or pinned by a clearance change, even when a selection
  re-render briefly shortens the end (HS2-4J9QFX). A reflow that changes the transcript's width (a
  resize, or the drawer's late layout after one) never unpins a following transcript, so in WebKit,
  which has no scroll anchoring, a stale shorter scroll position after the reflow is not read as the
  reader scrolling back (HS2-3KQVNM). Sending a message follows the new turn to the
  end at the next frame, but a reader who scrolls back before that frame runs (or on a slow host
  where it is delayed) stays where they scrolled (HS2-M3QF19). A short drawer chat (the default drawer
  gives it about 262 px at 390x844 and at 1280x800) compacts that floating form so the transcript
  keeps room (HS2-SZZGC6): below a 480 px chat height the stuck banner shows its one-line short form
  (same warning tone, icon, and Stop), and the draft grows to 3 rows; below
  320 px it grows to 2 rows. A longer draft scrolls inside the MessageComposer. A taller or maximized
  drawer and the dialog keep the full banner and six rows. The selection bar appears only while
  messages are selected (HS2-0T1TM5). The drawer passes its measured
  content height as `AIConversationProps.availableHeight` (`embeddedComposerLayout`). A turn
  another client started is
  timed from the connection snapshot and its own events. Native activity and permission
  events provide specific progress text, and connection-matched permission requests reuse the
  standard decision card inline. Completed, failed, and interrupted outcomes remain on their
  turn. A turn that ends without text but recorded tool activity after its prompt says what
  it did ("Finished without a written reply after N actions: …", at most three distinct
  summaries plus a count). Only a turn with neither text nor activity shows "The turn ended
  without output." A usage event with zero tokens and no cost is ignored, so a turn never
  shows `0 tokens` (HS2-M5GN19). Transcript, activity, running-turn recovery and unsent drafts
  live in an origin-scoped IndexedDB record per conversation (HS2-QZYZEB). The client validates
  recovered records independently and removes the retired LocalStorage history key without importing
  it. Streamed changes are coalesced after 250 ms of quiet or at least once per second during a
  sustained stream. Completion and page hide start writes for changed conversations. Explicit
  client reload and desktop close wait for pending conversation writes, while an unavailable
  storage backend leaves the live conversation usable (HS2-TC93GZ, HS2-QZYZEB). In-memory state
  accepts each event in order, while the app publishes stream-driven conversation views at most
  once per 80 ms; turn completion and direct user actions publish immediately (HS2-0PFQ8V).
  A chunk that only adds text to the streaming answer writes into that message's own bubble
  instead: its Markdown body is a client-updated slot (`data-morph-skip-children`) that
  `conversation-stream-render.ts` re-renders and keeps following the transcript end. The
  last-activity text and tab summaries follow the state as value holes, with no app render
  (HS2-AP0W1V). A tool step or other stamped event that changes only the running turn's progress
  text and timing updates the progress line and summaries in place too; it renders the app only
  when a plain value the last render showed changed, such as the line switching between working and
  a running tool (HS2-BWXC69). The first chunk, files, usage, activity, errors and completion still
  render the app, and the turn's final render owns the bubble again, so streamed output never
  re-renders the ticket list per chunk (HS2-G2AN7J).
  On server restart, the client pairs that history with the server's durable newest-first session catalog and recreates
  each latest connection/session before restoring eligible drawer tabs; corrupt local entries or
  one unavailable provider are isolated instead of discarding other conversations (HS2-YHQCS2).
  Once the server creates a terminal, refused browser preference writes leave the selected terminal
  live and its server name write active. Remembering its selection, visibility or name locally
  is best effort (HS2-QZYZEB).
  Stop appears only for a busy connection advertising `interrupt`. Stop's reply is the interrupt's
  accepted, still-busy snapshot; it applies only while the stored connection is busy on that turn, so a
  turn end that reached the client first is not put back in progress (HS2-80HD7K). Enter sends and
  Shift+Enter adds a line. Up and Down browse the conversation's own previously sent messages
  like a shell history: Up recalls only while the caret is on the composer's first line (or
  the composer is empty) and Down only on its last line, with no selection, modifier, or IME
  composition. The in-progress draft is set aside while browsing and returns after the newest
  entry; Up stops at the oldest. Blank sends are skipped and consecutive repeats collapse.
  Typing in a recalled message makes it the new draft, and each drawer chat and the dialog
  keep separate history (`clients/web/src/conversation-history.ts`, HS2-AJQKK0). Send, Enter, and history recall always address the conversation whose composer
  they come from, never whichever chat was last active; closing the dialog chat hands the active
  conversation back to the drawer chat the drawer has selected, so its toolbar's Stop and model
  menus address it again (`clients/web/src/conversation-composers.ts`, HS2-TZ88ZS). Plugins may advertise live model and effort changes, which the
  conversation applies to subsequent turns without changing provider. Closing a nested
  model or effort popup does not dismiss the owning conversation; only the conversation
  surface's own hide lifecycle closes it. The active effort is revalidated against every
  selected model's declared levels; unlisted models clear the inferred effort, and models with
  no effort support hide that control and
  omit effort entirely from subsequent turn requests. Connection refresh and transcript updates share the existing
  replay-safe WebSocket/long-poll stream—this surface adds no timer or simple polling.
  Each open project takes its change events from its real-time channels (docs/40 §40.16 to
  §40.20): the checkout-scoped `tickets` channel, the `host` channel and Terminal control's
  `terminal` channel, over the WebSocket with the genuine long poll as fallback. HS2-S17XGB removed
  the legacy change stream (`/ws/sync`, `/ws/poll`), the bridge's change mux
  (`/__hotsheet/change-mux/{ws,poll}`, `changeMuxPath`) and the legacy change-stream worker
  transport (docs/40 §40.21). HS2-WFNQKA removed both legacy server routes. The existing
  local-mutation barrier, acknowledgement suppression,
  reset recovery and event consumers receive the same `PollResponse` batches from every channel,
  and a bounded ledger of change-ring positions applies each change once (HS2-44YMZ1).
  The bridge refuses a project WebSocket path it cannot resolve (no open session, unreachable
  server) with an immediate 404 instead of leaving the upgrade pending until the client's
  2 s handshake timeout (HS2-CNWHW3).
  **Read-to-handshake continuity (HS2-SQKJYG, HS2-X5ARXN).** A project's ticket reads and its
  stream's first handshake run in either order. Each ticket-collection read records the server's
  `X-Hotsheet-Change-Cursor` stamp. The checkout-scoped tickets channel's `welcome` names the
  change-ring position it was served at; a read stamped below it replays that span once over
  `/rt/tickets/poll` (docs/40 §40.19). An idle start, where the stamp equals the watermark, issues
  no extra request and no second ticket read, so paged and continuation state stays as loaded.
  **Long-poll slots (HS2-GDF4ZJ, HS2-EZN3NY).** Every channel long poll takes one of the origin's
  four direct-poll slots (`realtime-poll-slots.ts` over `change-poll-slots.ts`). While no other
  poll waits for a slot, a poll holds its slot for its whole window; under contention each poll is
  capped at one second, a held poll yields after a one-second turn and is reissued with the same
  cursor, and a context that must wait announces it on a `BroadcastChannel`. A page therefore
  always has a change poll in flight: browser tests never wait for Playwright's `networkidle`. They
  wait on the state they need, or on the other requests settling with the channel long polls
  excluded (HS2-V94A8M). Origin-scoped Web Locks
  share those four slots across independent tabs and workers, including when SharedWorker
  is unavailable. A closed tab releases its locks (HS2-GDF4ZJ). A context without Web
  Locks (a plain-HTTP origin is not a secure context) or whose Web Locks implementation
  refuses it keeps the same four-slot cap with leases over a `BroadcastChannel` and still
  holds genuine long polls; it never sends fixed-interval requests (HS2-QS2P6B). A context
  posts a tentative claim ranked by when it began waiting, confirms it after a short settle
  window only if fewer than four confirmed or better-ranked claims are ahead of it (so the
  oldest waiter wins), and releases it when the poll ends. A newly opened context queries
  existing holds; leases expire 35 s after a hold starts, so a context that vanishes cannot
  keep a slot. A page that hides (closes, navigates away, or enters the back/forward cache)
  releases its leases on `pagehide`, as Web Locks do, so the other tabs reclaim them at once;
  the listener is registered when the lease channel first opens, never at import. A page
  restored from that cache forgets the claims it knew of, since it may have missed releases
  while frozen, and queries again (HS2-S3RHFP). Contexts that use Web Locks and contexts that
  use leases do not count each other's slots: both are per origin, and Web Locks availability
  follows the origin's secure-context status and storage policy, so the contexts of one origin
  agree. A sandboxed or opaque-origin context that is refused locks also has its own
  `BroadcastChannel` scope, so it could not join the origin's leases anyway. A context that has to wait announces it, and holders yield after the one-second
  minimum turn. Waiting sends no requests: it wakes on a release, an expiry, or an abort.
  Without `BroadcastChannel` either, a context cannot see the others and holds one slot.
  **Sharing (HS2-BR87BQ).** Channel sockets share one browser socket per web host through the
  channel mux, and with the off-by-default `hotsheet.change-stream-worker` local setting the
  change-stream SharedWorker relays every tab's channel sockets on one mux socket per web host
  (`hotsheet.change-stream-shared-worker=false` keeps the sharing to the tab). Closing one tab
  only ends that tab's sockets (docs/40 §40.20,
  [22](22-ui-responsiveness-profile.md#shared-change-stream-worker-prototype)).
  While the dialog is closed, streamed transcript/activity state remains retained but the
  conversation surface is not mounted and does not subscribe the application root to those
  high-frequency signals. Opening it projects the accumulated transcript in one pass; background
  tool output cannot cause a root-render storm or disturb unrelated controls.
  In an open transcript, settled rows reuse their render identity across unrelated updates.
  The rows after the latest user message keep their nodes when the turn completes, so a following
  transcript keeps its last message above the composer. They join the keyed history on the next
  send (HS2-P5FKWX).
  Usage events attach token/cost metadata to the active assistant turn and derive a
  conversation total without a second counter; unknown cost is labeled unavailable. The same
  stream's normalized activity events are session/connection matched into the shared bounded
  transcript sequence, grouping adjacent activity while preserving their position between
  messages. Activity groups are borderless and transparent, like the ticket sidebar's activity
  notes, and gain an outline only while they lie inside the selection: both the nearest message
  before the group and the nearest message after it are selected, so a skipped gap in a
  non-contiguous selection never outlines its activity (HS2-72GEX0, HS2-WV88W3). Each group starts collapsed to its most recent
  item; clicking the group, or its header disclosure button (`aria-expanded`, keyboard
  operable), toggles between that line and every item. A new item arriving while the group is
  collapsed replaces the visible line, and an expanded group stays open as items append. Clicks
  on an item's feedback controls or links, or that finish a text selection, do not toggle it,
  and message selection is unaffected (HS2-Y3SGH3). Each Activity card carries one persistent,
  accessible AI-generated/may-contain-errors
  cue instead of repeating the disclosure on every row; row feedback retains its originating tool
  identity. The cue uses 8px between attribution and feedback, 4px inside each connected cluster,
  and keeps its 32px feedback targets plus 12px glyphs as explicit geometry (HS2-4Y6SM9).
  Long summaries remain contained, and backtick-delimited commands render as wrapping
  monospace code (HS2-4NYP8C, HS2-3NG164, HS2-0YES4Y). The
  dialog uses the shared compact dialog header instead of stacking a second application header
  beneath the platform dialog title. Its secondary line reports useful ready/working/message-count
  state instead of continuously exposing the opaque session id. Plugin-provided model and effort
  choices carry visible labels, and user-authored Markdown keeps loud-surface contrast throughout
  its nested content.
  Its full-width composer floats above the message stream as one rounded, elevated surface:
  the auto-growing textarea has no separate border, a small inner toolbar carries the round
  Lucide up-arrow send action without a visible keyboard hint (the field announces Enter through
  `aria-keyshortcuts`; HS2-3VQSZD), and the transcript reserves enough bottom padding
  that its latest message remains readable above the overlay at wide and narrow sizes. In the
  bottom drawer, the embedded conversation remains height-bounded and the transcript alone
  scrolls, so a long conversation cannot push the floating input below the drawer viewport.
  Retrying preserves the earlier transcript and activity
  while clearing the stale failure. A launch failure is presented as a contained alert and keeps
  the underlying Codex daemon diagnostic, so failures such as an invalid control-socket path are
  actionable instead of collapsing to an unexplained exit status. Opening a populated transcript
  starts at its latest message; streamed growth remains pinned while the reader is already at the
  bottom, but never pulls them away from older messages they intentionally scrolled back to read.
  Rerenders that do not add content — selecting, extending, or clearing a message selection — keep the
  message being read at the same screen position, even when the selection bar moves the scroller.
  Messages can be picked while scrolled back through history. Sending a
  message is an explicit continuation, so it returns the transcript to its latest edge and pins it.

  The conversation's model/effort selector and native Save/Stop buttons render through
  `AIConversationToolbar`: in the dialog's header toolbar, and, for a bottom-drawer chat, in
  the drawer's tab toolbar beside its own actions. The embedded drawer chat has no title bar
  or settings row of its own, since its tab already names it (HS2-DMH8MX, HS2-59F7WK). On the
  mobile layout the drawer chat is read-only, as a drawer terminal is: its tab toolbar omits the
  chat's controls, and focusing its composer opens the chat full screen through the drawer's
  focus mode (HS2-JQPRXV). The full-screen chat shows a compact bar with the chat's controls and
  **Exit**. Text is entered only there; Exit returns to the drawer with focus on the chat's tab
  and keeps the draft. Desktop and tablet-landscape layouts keep the controls in the rail and
  never enter focus mode (HS2-RDF0YF). The
  selector combines the brain icon, current model, and disclosure in an evenly padded dropdown
  trigger; the current effort stays in its menu rather than the header label (HS2-XWSXWD,
  HS2-PP5ZN7, HS2-Q800AX, HS2-KSBXXG). Its popup opens upward from the drawer and downward
  from the dialog header;
  the menu shows the current provider, model, effort, and permissions. The phone dialog uses
  the tool name alone as a compact title and omits the redundant bot tile to leave room for
  that summary. Buttons sit in Kerf `ToolbarControlGroup`s (compact borderless in the drawer); the
  group owns button geometry and keyboard focus treatment.
  Save is disabled for empty or active transcripts, and Stop appears only for an
  interruptible active response. Both controls preserve their production actions and
  keyboard activation. The dialog subtitle carries the conversation totals inline with the
  message count (`2 messages • 39K tokens • $0.23`: whole-unit compact tokens, cent-rounded cost,
  `<$0.01` for a nonzero sub-cent total, and absent, zero, or unpriced totals omitted) instead
  of a separate header usage pill, so it fits at every width; per-message usage remains
  available (HS2-WXVAF3, HS2-P415F0).
  Per-message token, cost, and model text uses Kerf's quiet tone so answer content remains
  primary in ordinary and selected message bubbles (HS2-ZKVW4P).

  Completed transcripts can be saved from either conversation presentation. Messages remain
  directly selectable in the live transcript, in the drawer and the dialog alike, with
  conventional single and multi-selection (HS2-WV88W3). The toggle modifier is normalized per
  host platform: Cmd on Apple platforms, Ctrl elsewhere (Ctrl-click stays the macOS context menu).
  - A plain click selects only that message; clicking the sole selected message again clears it.
  - Cmd/Ctrl-click adds or removes one message and makes it the anchor, so a selection may skip
    messages.
  - Shift-click selects every message from the anchor to the clicked one, replacing the rest;
    Cmd/Ctrl+Shift-click adds that range to the existing selection. Without an anchor, Shift-click
    acts like a plain click.
  - On a focused message, plain Enter/Space selects only it; Shift or Cmd/Ctrl with Enter/Space
    extends or toggles exactly like the matching click.
  - Modified clicks never extend the page's text selection, while a plain click that ends a text
    drag is treated as reading and leaves the selection alone.
  - Ranges, gaps, and copies follow the transcript's displayed (sequence) order.
  - If a render replaces the focused message row or activity disclosure, focus returns to the
    corresponding control in the same transcript and presentation. The person's choice to move
    elsewhere takes precedence (HS2-P5FKWX).
  - With nothing selected, the selection bar is absent so the transcript gets the space. Selecting a
    message shows the count with Copy, Download, and Clear; clearing the selection removes the bar again
    (HS2-0T1TM5). The bar is its own non-scrolling row above the transcript scroller in both the
    drawer and dialog, so it never covers a message while shown, whether the transcript is pinned
    to its latest message or scrolled to the top (HS2-C4RTVS).
  - While messages are selectable, the timeline is one Kerf `List selectionMode="multiple"`
    grid labeled "Conversation Messages" (`aria-multiselectable="true"`). Each message is a
    `ContentItem selectionMode="multiple"` row with `aria-selected`, and Up/Down/Home/End move
    between message rows. Activity groups and skipped-message dividers between messages are
    non-selectable `ContentItem gridRow` rows with one gridcell; Kerf keeps these rows out of
    the arrow sequence and gives the selectable messages one roving Tab stop (KF-RAEXQ7).
    Permission cards, progress, and failures stay outside the grid in the
    transcript region. Without a selection owner (live previews), no grid or row roles are
    rendered (HS2-S9W63Q).

  Copy writes the selected messages as Markdown and inserts an italic `N messages skipped` line
  wherever a run of unselected messages lies between two selected ones. Leading and trailing
  exclusions get no marker. Right-clicking a selected message offers Copy and Download for
  the selection; right-clicking an unselected message offers those actions for only that
  message, leaving any selection intact. Shift+F10 and the Context Menu key open the same
  menu on a focused message row; links, file controls, and text the reader selected before
  the right-click retain the native browser menu. The word a secondary click itself selects
  (WebKit and macOS select it before `contextmenu`) still opens the message menu (HS2-FZ4RQN). Opening and dismissing the menu preserve the transcript's reading position
  at desktop and phone widths (HS2-BT9MD3), including on a slow host where the menu renders
  before the browser dispatches the reader's scroll event, and after a resize recentres or
  narrows the dialog: only the selection bar's movement within the conversation is compensated
  (HS2-TG2ZV3). Download opens the existing export wizard scoped
  to those message ids. The selection bar provides Download on touch devices (HS2-YR405B).
  Save reuses the current
  selection instead of asking for it again. With a selection, the compact wizard
  first offers only Entire conversation or Selected messages (any set, contiguous or not); with no selection it skips that scope
  step because the full transcript is the only possible result. The bundle-contents step presents
  optional contents as one vertical list and opens the host folder picker from Save, without a
  redundant review step or internal bundle-file inventory. Popup lifecycle events from
  controls inside the wizard never dismiss the wizard itself. Its major regions, body, within-group
  controls, and connected labels use Kerf's canonical 24/16/8/4 px spacing relationships
  (HS2-4Y6SM9). It creates a portable `.hotsheet-chat`
  directory bundle. Every bundle contains `manifest.json`, a
  readable `transcript.md`, and lossless `conversation.json`; optional `summary.md`, attachment,
  and original-media entries are explicit. Structured file references emitted with assistant
  messages retain stable ids, filenames, MIME types, and source URLs in conversation state; only
  references from the selected messages and enabled bundle categories are fetched byte-for-byte
  and sent to the already validated asset writer. The browser receives only an opaque destination token,
  while the trusted local bridge validates sizes and identities and owns all filesystem reads and
  writes. Selecting an existing bundle requires an explicit overwrite or same-conversation
  re-export, with revision lineage recorded in the manifest. Saved conversation bundles reopen
  from the terminal-drawer New menu. A selection that ends before the live transcript tail opens
  read-only; a tail-ending selection with a compatible project/session reconnects to that session
  and can continue. Continued turns remain live-only until the user deliberately saves again.

  A non-contiguous selection keeps its gaps through a save (HS2-BZB93V). The request and
  `manifest.json` carry `skippedBefore`, a map from each selected message after the first to the
  number of messages left out just before it. The bridge rejects counts that name a message
  outside the selection, name the first selected message, or are not positive whole numbers, and
  refuses to reopen a bundle whose manifest counts fail the same check. `transcript.md` gets the
  same italic `N messages skipped` line Copy writes. Reopening keeps the counts on the conversation
  state, and the transcript shows a dashed `N messages skipped` divider at each gap. Copying from or
  re-saving a reopened selection adds those earlier gaps to any newly skipped messages, so a gap is
  never silently lost. A corrupt persisted count map is dropped without discarding the conversation.

  The repository row is also the checkout's compact status chip. It distinguishes clean,
  dirty, ahead, behind, conflicted, and unavailable states from the checkout-scoped status
  snapshot. Activating it opens a repository popover with branch/upstream identity and the
  complete ahead, behind, staged, unstaged, untracked, and conflicted counts. Repository
  failures remain local to this surface instead of hiding the project, and its explicit
  Refresh action asks the server for one remote check, then reads the status once. The
  server monitors each open checkout off the project-open request path, driven by the platform's native recursive filesystem watcher
  on every platform, including FSEvents on macOS (HS2-4S9ENS). Events coalesce until they
  pause (175 ms), or for at most one second during a continuous stream. The monitor then
  re-reads Git's porcelain-v2 status fingerprint, at most once every 750 ms, and announces
  only a changed fingerprint. Events under paths Git ignores, and under `.git/objects` or
  `.git/logs`, are dropped before that read. On macOS up to eight ignored directories
  (build output such as `target/` and `node_modules/`, agent worktrees) are excluded from
  the stream itself, so the file-event service never delivers their churn (HS2-2HZN2C,
  `docs/03-indexing-and-query.md` §3.4). The ignored set is re-learned after every status
  read, and a linked worktree's external Git directories are watched too. An idle checkout spawns no `git` process. Starting a native stream can take
  seconds on a busy Mac, so until it is live the monitor polls the fingerprint every 750 ms
  as a bridge. If the native watcher cannot start at all, it falls back to that poll with a
  two-second idle backoff. Changes are announced as checkout-scoped `repository_changed`
  invalidations over the existing WebSocket/long-poll stream; on Linux the inotify stream
  and on Windows the ReadDirectoryChangesW stream deliver them, including index-only changes
  and a linked worktree's HEAD changes in its outside Git directory (HS2-DM0ES8,
  HS2-YVGXYA). Every Windows spelling of a checkout root registers one checkout and one
  monitor. The active client then fetches one authoritative
  snapshot; activating a project also loads its status once. Ticket collection refreshes,
  including live ticket invalidations and batch operations, preserve the current repository
  snapshot without requesting Git status. The status surface never introduces simple polling.

  **Remote freshness (HS2-QFCZFM).** The local status compares HEAD with the last-fetched
  remote-tracking ref, so a push from another machine stays invisible until a fetch. The
  popover's synchronization table therefore has a **Remote** row. Its value is the result of a
  read-only `git ls-remote` of the branch's configured upstream (`branch.<name>.remote` and
  `.merge`, never an assumed `origin/main`):

  - **Matches last fetch**: the remote tip equals the tracking ref.
  - **Changed since last fetch**: it differs. This is never labelled "behind", because the
    ancestry is unknown without the objects.
  - **Unknown**: the check failed. The row keeps the last successful check time and the
    redacted one-line reason, and the previous tip is retained.
  - **Not checked yet**.
  - Unavailable states: no branch to compare (detached HEAD), no upstream branch, upstream is a
    local branch, and remote branch not found.

  The time shown is an absolute local check time, so no clock ticks. The check never fetches,
  downloads objects or moves a ref; an explicit `git fetch` stays the way to learn exact
  divergence. A fetch that moves the tracking ref turns _changed_ into _matches_ on the next
  status read without another remote check.

  The check is event-driven only (the maintainer's choice on HS2-QFCZFM; no fixed-interval
  polling):

  - The server checks once when a client first reads a checkout's status for an upstream in
    its lifetime (the project opening), in the background.
  - The popover's Refresh runs `POST /checkouts/{reference}/repository/freshness`.
  - A remote-change hint for the checkout's bound `checkout:` source, for the branch the
    checkout follows, and the hub's recheck after a first connect or a reconnect that could
    not vouch for its gap (HS2-1XZ36Z, [37](37-remote-change-notifications.md) §37.5). A hint
    for another branch, another repository or a duplicate delivery contacts nothing, and its
    advertised tip is never used.

  Checks for one checkout are serialized and coalesced at the trailing edge. A request that
  queued behind a running check reuses the answer of a check that started after it arrived,
  never the one already running, which may have read the remote before the push the request
  is about. However many requests arrive during one check, at most one more runs. A check
  publishes `repository_changed` only when the observed tip, branch
  presence or success/failure changes, so a repeated check of an unchanged tip is silent. There
  is no automatic retry, so an offline or auth failure waits for the next open, hint or
  Refresh. HTTP transfers give up after 30 stalled seconds, and prompts are disabled.

  The real inspector's attachment surface materializes ordinary-sized browsed and
  dropped files before upload, so a macOS promised screenshot cannot disappear while
  `fetch` lazily reads it. Empty, unreadable, and short-read files are rejected with
  actionable guidance while valid siblings continue. Accepted files go to the selected
  ticket's checkout-scoped attachment endpoint. Unicode filenames—including the narrow
  no-break space macOS inserts into screenshot names—are percent-encoded into an
  ASCII-safe transport header and decoded by the server before sanitization. The client then refreshes both the
  selected ticket and project rows from the authoritative response.
  Attachment upload endpoints accept bodies up to 100 MiB so ordinary screen recordings
  are not rejected by the framework's smaller default body limit; the larger allowance is
  route-specific and does not loosen JSON request limits.

  Files selected in one browse/drop gesture share a durable attachment batch id and human
  actor role. Later human upload gestures reuse that batch until a durable ticket-status
  activity begins the next workflow round; an upload gesture alone never advances the round.
  The tab groups both its compact rows and gallery previews into friendly human/AI rounds
  without persisting round numbers, and labels missing provider/legacy metadata as Legacy /
  Uncategorized. Text and nested icons (the group title, row icons) share the inset text edge,
  while bordered or filled elements (the purpose pill, the attachment rows) share the rows'
  outer border edge (HS2-HMX9YH). Media previews form equal auto-fill columns of at least a
  220 px tile (160 px on phones) with no inline inset, so the first column starts and a full row
  ends on the attachment rows' border edges, while a lone preview in a wide panel keeps one
  column (HS2-Q9SGTC, HS2-KEZ0EY). Each transparent group reads as a titled section: its label switches to an
  inline editor on double-click; Enter saves, Escape cancels, and focus returns to the title
  control after the updated group renders (HS2-34SE3Z). Application state owns which label is
  being edited, per surface (the inspector or each reader frame), so a live ticket update that
  rerenders the panel keeps the editor open with its typed draft (HS2-SG0AZY). The label follows the ticket
  text autosave rule (HS2-0QQHSZ): keystrokes update a controlled draft and, after 150 ms, a
  local recovery copy keyed by project, ticket, and batch with the label the edit started from.
  The one server write happens when focus leaves the editor (Enter blurs it) or the page hides,
  merged against that edit-start label, and the editor shows its draft until the write commits.
  A newer label that changed other words is three-way merged into that write and announced with
  the merge toast once it commits. A newer label that overlaps the user's change is never
  overwritten: nothing is written, the editor closes, the recovery copy stays, and the batch shows
  the conflict card described below (HS2-ESHNH3). An editor left open after a page-hide write
  continues from the saved label.
  Enter or Escape returns keyboard focus to the batch title once that write settles and the
  editor closes, however long the save takes (HS2-VRBDPV). Reopening the batch restores an
  unsaved copy with the ticket fields' restore rules: a copy that a newer label changed in other
  words is three-way merged and announced with the merge toast (HS2-JJ3R1G), and a copy that
  overlaps the newer label is never discarded. The editor stays closed and the batch shows the
  ticket fields' conflict card with both versions and an editable merged value; Use Theirs drops
  the copy, and Apply Merged Value writes once and drops the copy only after that write commits.
  The card belongs to its surface, ticket, and batch, so a linked reader frame shows its own
  (HS2-9DQXGY). Escape in any inline editor of the inspector (the
  batch label, the title, notes, details, tags, and the blocked reason) acts on that editor only: the
  label restores its value, the others finish their edit (blur autosaves), and the key stops there,
  so the narrow-layout inspector overlay stays open until a second Escape outside the editor
  (HS2-Q2T01A). Its purpose remains a compact tag-sized control. Files
  move between groups by dragging either the file row or its media-grid preview (without a
  separate handle glyph). Preview drags use the existing attachment identity and never fall
  through to the upload path or create a copied attachment; only
  the current group target receives a focus outline, and a New group target appears while a
  file is being dragged. The item menu exposes Rename, which opens an inline filename editor
  in the owning attachment row (HS2-WMZ6Z5). Typing updates controlled state and a 150 ms local
  recovery copy; blur, Enter, or page hide finishes the edit. Escape restores the original, and
  blank/unchanged names send no mutation. Failed writes retain the draft and error for another
  finish attempt. The destination remains the captured project, qualified ticket, attachment,
  and reader scope. When the reader switches between desktop and phone, the same attachment
  keeps its open filename draft, focus, and text selection until the person finishes or
  cancels the edit (HS2-70JPMF). The presentation remains usable at
  narrow widths without turning purpose tags into full-width fields.

  Notes resolve `attachment:filename` and cross-ticket
  `attachment:[TICKET-SLUG]filename` references. Inline-code references preserve spaces;
  their CommonMark delimiter expands beyond the longest run when a filename contains backticks,
  so every valid attachment filename remains representable.
  ordinary no-space references and standard Markdown link/image destinations are also
  accepted. Matching prefers the longest real attachment filename and leaves any trailing
  sentence punctuation in the prose, so `attachment:proof.png.` resolves `proof.png`.
  When that filename is already present on the loaded ticket, previews use the attachment's
  immutable id route; the by-name route remains the fallback for references whose target
  metadata has not been loaded. This keeps an inline preview and its gallery action on the
  same concrete attachment even when filenames or trailing prose are ambiguous.
  Missing ticket or filename targets do not reject a note (attachments may be uploaded next),
  but mutation callers receive prominent actionable warning feedback. Attach output leads with
  this filename syntax rather than its opaque storage id. Git-backed
  note writes also translate unambiguous bare attachment ids in ordinary prose into resolvable
  same-ticket or cross-ticket references, while retaining literal ids in code, URLs/paths, and
  ambiguous filename cases. Browser-compatible bare
  references and explicit image destinations render inline; explicit Markdown links
  remain compact links even when their target is an image, while other references
  ask the host to open the file with its default application. Right-click actions can
  download, copy the durable reference or host path, and reveal the file using the host
  platform's file manager. Inline image controls remain intrinsic-height block content,
  so later Markdown cannot overlap an image while it loads or after it is scaled. Copying
  a reference or resolved host path reports success through the shared transient toast,
  never by inserting a persistent status label into the attachment panel. The attachment
  context menu flips inward from every viewport edge and becomes internally scrollable
  when the viewport is smaller than the menu. Its pointer anchor stays at least 8 px
  inside the viewport when space allows. A menu button's
  menu opens below the button when it fits and above it otherwise (HS2-52JZA3).

  Plain uppercase ticket references such as `HS2-BD09B6` in details and notes render
  as accessible links. An inline code span whose entire content is one ticket reference
  (the code-formatted slug FEEDBACK NEEDED and other AI notes use) links the same way while
  keeping its code chip; code holding other text, code blocks, and existing links stay
  unlinked (HS2-5T33YV). Activating one searches exact slugs across every open project:
  one match opens an exact reader layer above the current inspector or reader,
  no match reports a transient toast, and multiple matches open a compact source chooser
  rather than the advanced-search surface. If a source failed or returned partial or
  truncated candidates, a miss toast says that the search may be incomplete. Delivered
  exact matches remain usable with an incomplete-search warning. Canceling a lookup
  discards its late feedback (HS2-34GBG0). Copies of one ticket open in several tabs (for
  example a local and a remote clone of one project) are one match, not a choice: matches
  with the same slug and the same Hot Sheet ticket ULID (`native_id`, minted once and
  carried by sync, while each clone's store hash differs) open the best copy directly. The
  best copy is the most recently updated; among equally recent copies, a local tab's;
  otherwise the first. Provider ids that are not ULIDs, such as issue numbers, never merge,
  and different tickets that share a slug still get the chooser (HS2-MBFGRV). The chooser separates its major regions by 16 px,
  keeps adjacent result rows connected at zero gap, uses 8 px row insets with a 72 px minimum
  row height, and gives connected ticket/source metadata 4 px of air (HS2-4Y6SM9). The explicit `@<project-id>/<ticket-slug>`
  form, for example `@product-docs/HS2-BD09B6`, limits resolution to one open project and
  makes cross-project links unambiguous. A linked reader identifies its owning project and
  stack depth, and links inside it may push further layers without changing the workspace's
  selected project, ticket, or list/column view. Only the top reader is modal and interactive.
  A link-opened reader is read-write like a reader opened any other way (HS2-KRVWKF): when
  its own provider grants `update`, the top layer edits title, category, priority, status, tags,
  Up Next, details, blocked reason, and notes, routing every write to that layer's owning
  project and qualified ticket identity. Title and tag edits flush before the layer closes; a
  provider without `update` keeps the layer view-only. The top layer also adds notes (gated by
  its provider's `notes` capability), deletes them (`note_delete`), and records git started
  phases from its status menu when its ticket's own project serves it from a git source
  (HS2-ANRXAE); the workspace reader offers the same started-phase submenu. Each linked layer
  owns its new-note composer and its inline feedback replies and choice selections, so two
  readers never share a draft, even for the same note id; a new note is submitted explicitly
  and frame reply drafts are not session-persisted. The top layer also manages its ticket's
  attachments (HS2-W8VEMP): upload, batch label and purpose, regrouping, rename, remove,
  host open/reveal, and gallery markup all target that layer's own ticket through its owning
  project, gated by its provider's `attachments` and `attachment_edit` capabilities. Each layer's
  Code Review tab loads its own ticket's commits from its owning project when selected, shows
  the commit list, empty state, or load error like the workspace reader, and opens a commit's
  diff against that project (HS2-9Q4AFB).
  Imported HS1 references resolve through each ticket's retained legacy number, including
  single-digit `HS-1` through `HS-9`; other one-character suffixes such as `AB-1` remain
  ordinary text so the legacy exception does not broaden the general slug grammar.
  Close or Escape removes one layer and restores focus to the link that opened it; unwinding
  the final linked layer returns to the unchanged inspector or editable workspace reader.
  A linked reader whose provider cannot edit existing attachments (`attachment_edit` false)
  keeps its batches view-only: label and purpose controls are disabled, and no relabel or
  regroup action is exposed (HS2-QZFZA8, HS2-W8VEMP). Media opens from that linked ticket in
  its own gallery, whose attachment menu and markup act on that ticket too. An action from a
  layer that has since closed resolves to no ticket rather than the workspace selection
  (`clients/web/src/attachment-owner.ts`, HS2-KKB9VF).
  References already inside Markdown links, inline/fenced code, or attachment controls
  remain unchanged.

  A failed or partly unreadable attachment add, a refused attachment group update or removal,
  and files a new ticket could not attach are announced in one toast, never the app-wide error
  banner, and the Attachments tab keeps the reason in its status line (HS2-M4P3QM).
  The Attachments tab keeps the complete file list and adds a responsive, wrapping
  grid of 160px square contained previews for browser-compatible image and video
  formats, including SVG, MP4, MOV, M4V, OGV, and WebM. Grid videos do not preload
  media and never autoplay; once their poster is ready, the client removes and reloads
  their source so later application renders cannot leave a hidden decoder or request alive.
  Loaded posters use revocable local blob URLs so the grid can release its video source.
  A later render that morphs the rendered server poster URL back onto a hydrated preview gets
  its local poster restored, without another fetch (HS2-E2YQMF).
  Their poster uses one predictable attachment `thumbnail`
  GET/PUT endpoint backed by a SHA-256 content-addressed host cache. Web clients seek and
  draw a frame with native video/canvas APIs and upload the JPEG during browser uploads;
  the first capable browser viewing an older or CLI-created video lazily backfills a
  missing poster. Existing posters short-circuit generation, while concurrent idempotent
  writes are last-write-wins. Missing posters, unsupported codecs, and generation or
  upload failures leave the original video playable and never prevent opening its ticket.
  A headless host may opportunistically use an already-installed `ffmpeg` executable
  (`HOTSHEET_FFMPEG` can name one outside `PATH`), but HS2 neither requires nor bundles it
  for posters and its absence is only a cache miss, not a setup failure. The original video response uses its native media MIME type,
  advertises byte-range support, and streams only the bounded file span selected by a
  valid single-range `206` response instead of loading the whole attachment into memory,
  so Safari and other media engines can discover duration and seek normally. The browser-native
  flow and server cache contract are identical on macOS, Linux, and Windows.
  A preview or inline image opens the same full-screen native modal media gallery. Media opened from
  a stacked (linked) ticket reader belongs to that reader's ticket and project, not the workspace
  selection: the gallery lists, navigates, and addresses that ticket's media, and because linked
  readers cannot edit attachments its markup is unavailable (HS2-97E0QR). It occupies a
  newer top-layer position when launched from a ticket reader, and Escape consumes only the gallery
  before returning interaction to the still-open reader. The gallery dialog sizes itself to the
  dynamic viewport (`100dvh`/`100dvw`, static units as the fallback) so an offset layout viewport
  such as an opaque iOS status bar cannot push its footer off screen, and its toolbar and footer
  claim the device safe-area insets so the navigation, close, zoom, and markup controls stay in
  the safe area while the chrome surfaces still reach the edges (HS2-5TYNAS).
  A two-finger pinch begun over the scrollable media stage steps the gallery's own media
  zoom instead of magnifying the page, leaving the toolbar and footer at their normal size
  and position. One-finger panning of zoomed media remains native; gestures outside the
  media stage retain the browser's normal behavior (HS2-BM78ME). Videos remain paused initially and
  use native `preload="auto"` so the browser presents the decoded first frame rather than
  carrying the grid thumbnail poster into the full-screen player. Scrubber input assigns the
  requested precise time directly to `HTMLMediaElement.currentTime`; the browser owns seek
  coalescing and frame decoding exactly as it does for an ordinary native media control. Hot
  Sheet does not start hidden playback, serialize seeks, gate input on frame callbacks, or
  require a user-visible play/pause cycle. They expose only Hot Sheet's custom play/pause, scrubber, time, and
  volume controls, never a second native browser control strip. The volume icon opens
  a click-persistent popup containing both the slider and mute action; only clicking
  outside that popup dismisses it. Playback ticks and scrub input update the live gallery
  imperatively and commit state only at interaction boundaries, avoiding application-wide
  Kerf renders for every media event. While a paused scrubber owns focus, delayed `timeupdate`
  events cannot overwrite its live value or reset an in-progress scrub to `00:00`; playback
  updates resume normally as soon as the video plays. When the video canvas has focus, Space or K toggles playback,
  Left/Right step one 30-fps frame, Shift+Left/Right and J/L jog one second, and Home/End seek
  to the media boundaries; video jogging never activates the image-gallery navigation path.
  Closing or changing gallery media explicitly pauses the prior video, removes its URL,
  clears any stream source, and reloads the source-free element before unmount so decoding,
  network, and media events cannot survive repeated gallery sessions. The playback footer occupies layout space below the media
  stage, so both contain and cover scales are calculated from the space that remains.
  Full-screen media preserves the source image or video's square outer geometry: the
  gallery does not add corner rounding to either the media or its sizing wrapper.
  The gallery retains its dark light-mode appearance under both device and explicit app
  dark preferences, including annotations, playback, volume popup, and zoom controls.
  Its dialog scopes `color-scheme: only light` so the shared inverse-neutral palette
  stays stable without duplicating colors or changing the surrounding app's theme.
  Images and video retain their original colors; no theme filter is applied (HS2-1CACB4).
  Its filename uses inverse toolbar text, while navigation, action, close, and zoom
  controls all use the shared dark ToolbarControlGroup tone so translucent backgrounds,
  borders, icons, and hover states retain contrast over arbitrary images. Gallery chrome
  uses canonical Kerf spacing: 24px between the media and viewport, 16px between peer
  toolbar groups, the volume popup's Kerf dark-tone AnchoredSurface chrome, and 8px within toolbars, timeline controls,
  footer controls, and connected popup actions; media-control dimensions remain explicit
  geometry rather than spacing tokens (HS2-4Y6SM9).
  Note-referenced images resolve to the same gallery identity as their attached-file
  thumbnail. Known Markdown images carry their immutable attachment id, and the gallery
  resolves that id (then ticket plus filename) before consulting potentially shared
  by-name URL aliases. Each image in a multi-image note therefore opens the media item
  the user actually selected; button, keyboard-arrow, and horizontal-swipe navigation
  continue from that item. Each cyclic navigation commits the new media identity and all
  per-item gallery reset state in one batched render, so refreshes or intermediate reset
  signals cannot restore the image that was just left.
  Swipe navigation arms only from a primary-pointer gesture on non-interactive media-stage
  space while markup and horizontal zoom panning are inactive. It follows one pointer and
  requires a 48px horizontal-dominant movement; controls, scrubbers, vertical motion, and
  cancelled gestures cannot change the selected attachment. Native video-slider drags
  therefore update the playhead and `currentTime` without resetting the media or annotations.
  Full-screen markup mode offers Select, Rectangle, Freehand, Arrow, Insertion, and Strike
  as named Lucide icon buttons in its floating toolbar, with the selected tool visibly pressed.
  Their accessible names and tooltips are sentence-case actions ("Select annotation",
  "Add rectangle", "Draw freehand", "Add arrow", "Add insertion mark", "Add strike-through")
  (HS2-3GR1NT).
  Rectangles and strikes use drag boxes; freehand records
  a path with a closed-outline toggle; arrows run from tail to head; insertion marks a click.
  Freehand samples are merged within three rendered screen points, lightly averaged twice
  without moving any point more than 1.5 points, and simplified within 0.75 points of a
  straight segment. Turns over 55 degrees and the exact endpoints stay fixed; the live
  preview is the path saved for both images and videos at every zoom (HS2-SXJYZJ).
  A click or tiny drag does not create a box, freehand path, or arrow. Each completed drawing returns to Select
  with the new annotation selected. Select moves bodies within the media, scales box and
  freehand outlines from edge/corner handles, and moves individual arrow vertices.
  Picking uses the rendered stroke within seven screen points or the filled area;
  overlapping marks choose the closest stroke, then smaller area, then newest mark.
  Markup mode keeps an annotation-notes panel beside the media on wider screens and in a
  fixed-height row below it on narrow screens. The panel lists every annotation and holds
  the selected Markdown note field, effective-intent chips (Kerf multi-select `ChoiceChips`,
  one checkbox and Tab stop per intent, HS2-HTRFDS), arrow start/end style selectors,
  and rendered note preview. Each arrow end can be none, open, closed, flat, open circle,
  or closed circle; the default is none at the start and closed at the end (HS2-4PHSMG).
  Selecting or editing a note only scrolls panel content; it does not change the media
  stage or its fit scale. An implicit shape-default intent is labelled in the chips.
  While the annotation note has focus, its text-editing keys, including arrows and Escape,
  stay with the field and do not navigate or close the gallery. After markup finishes,
  gallery arrow navigation resumes when focus moves to the media stage.
  Note typing is coalesced (HS2-WNMFCY): the field shows every keystroke, but the canvas
  label, notes list, preview, and undo history update once typing pauses for 150 ms, or
  immediately when the field loses focus, so long notes do not re-render the gallery per key.
  The note is part of the markup session and is still saved by Finish markup.
  The same coalescing applies to other fields whose app-state write re-renders a surface
  (HS2-9CWDSB): the Not Working note, the close dialog's duplicate-target search, the
  inspector's field-conflict merge text, and the saved-view name publish once typing pauses
  for 150 ms, or immediately on blur or submit; Cancel discards a pending draft. Inline
  feedback reply fields coalesce the same way (HS2-2YW8R3); typing into a different reply
  field, removing a reply, Respond, and No Response Needed flush or discard the pending text
  first.
  Duplicate (Command/Ctrl+D) copies the note
  and intents. Tab cycles annotations; Delete removes the selection; arrows nudge it
  by one screen point or ten with Shift; Escape cancels a gesture, tool, then selection.
  With the gallery open and markup off, an unmodified V, R, F, A, I, or S shortcut
  starts the same markup session as the toolbar and selects its corresponding tool
  (HS2-J02JH7). Focused text fields and modified shortcuts retain their own keys.
  A drawing tool plus Enter inserts its default shape at the visible media center;
  Enter in Select focuses the selected note. Undo and redo keep edits in the local
  session and no gesture writes during a drag. Video and animated-SVG annotations can be points or inclusive
  time ranges. New timed shapes span five percent of the media duration before and after
  the playhead, clamped at either media boundary. Timed shapes appear over the media only while
  the playhead is inside their range or its review tolerance (the larger of one second or one
  percent of the media duration), while persistent
  white wireframe-style indicators spanning every point or range remain over the scrubber
  regardless of selection. Selecting a visible annotation
  adds high-contrast white square-bracket range handles to the timeline; those endpoints can
  be dragged with a real pointer or adjusted with the arrow keys, replacing ambiguous toolbar chevrons. Only the
  selected annotation exposes adjustable range brackets, and clicking empty image or video
  canvas space clears the selection and its resize/range handles.
  Saved shapes remain visible when markup mode is off. The gallery draws rectangles,
  strikes with an X, open or filled freehand paths, arrows with independently styled ends, and
  insertion cursors with proofreading carets. Every stroke has a dark halo and uses
  the primary intent colour; unknown intents use a neutral stroke. Fixed-size
  number badges sit by each shape anchor, stay inside the media edge at every
  zoom level, and count across attachments in the ticket. Each shape's accessible
  label includes its number, shape, intents, and note. The selected note appears
  as sanitized Markdown in the notes panel. Shape-specific drawing and editing are
  covered by `HS2-C46J3X`.
  Modifier keys work as in the ux-review annotation editor (HS2-58BJ0P): Shift
  draws a square rectangle or strike, snaps an arrow end (drawn or dragged) to the
  nearest 45°, keeps a resized shape's aspect ratio, and keeps a move horizontal
  or vertical; Option/Alt draws a box centered on where the drag began and resizes
  about the center. Pressing or releasing either key mid-drag reshapes the drag at
  once, and the geometry is measured in rendered pixels. A straight arrow keeps a
  drawable box around its line.
  The gallery annotation action carries the current annotation-count badge, and media-grid
  cards with annotations carry a lower-right annotation marker so review work is visible
  before opening the media. The gallery action menu includes Remove so a user can verify
  the full-size image or video before deleting it; removal closes the deleted media view.
  Annotation geometry and time are stored on attachment metadata, so zooming, resizing,
  reopening, and git synchronization do not change their meaning. Full-ticket REST, MCP,
  CLI, and AI worklist reads all use the canonical ticket attachment shape, including the
  complete annotation ids, rectangles, time ranges, and text; annotations are therefore
  part of the ticket context presented to an AI rather than client-only state.
  Markup edits remain local while the annotation mode is open. Finishing markup or closing
  or navigating away from the gallery persists the complete batch once. A changed batch
  atomically adds one activity note that links the attachment and lists each added, updated,
  or removed annotation with normalized percentage bounds, optional time range, and caption;
  an unchanged session performs no write and adds no note.
  While a changed annotation or crop batch saves, the gallery keeps its edit snapshot and
  defers a requested close or media change. If the request fails, the draft and preview stay
  visible with Retry save and Discard changes controls. Retry sends the current draft once;
  Discard restores the persisted attachment state. A successful retry resumes the requested
  navigation or closes the gallery (HS2-VXCSMZ).
  The client annotation workflow (HS2-8SD6XQ) keeps the session snapshot,
  canonical crop projection, endpoint choice, queued navigation, failure message,
  and retry/discard transitions independent of DOM and canvas effects. The gallery
  adapter sends requests through the owning project, applies server-returned ticket
  state, and renders the result. A revision conflict names the changed attachment in
  the gallery's save banner and retains the draft and original revision through retries.
  Discard after a conflict reloads the full authoritative ticket through the owning
  project before replacing the draft and resuming queued navigation. A failed reload
  keeps the draft and offers another discard attempt. A removed attachment closes the
  gallery when no other media was requested. A subsequent edit uses the refreshed
  attachment revision (HS2-MPVP8H).
  For a supported PNG, JPEG, WebP, GIF, AVIF, BMP, ICO, or SVG attachment on a provider advertising `attachment_crop`,
  markup also offers Crop in a regular floating ToolbarControlGroup; Restore Original appears
  beside it when a crop exists, and the active Crop button shows its pressed state. Dragging
  a rectangle on the untouched original previews a crop measured in original image pixels.
  The original bytes stay stored, and one replaceable crop
  rectangle makes normal previews, Markdown images, downloads, and AI image fetches show the
  derived rendition. The gallery shows the original while changing a crop; Restore Original
  clears it. Annotations retain original normalized coordinates. The gallery projects them
  into the cropped view, clips marks at its edge, hides fully excluded marks, and restores
  them exactly when the crop is cleared. Saving markup persists crop and annotation changes
  together with one activity note. The explicit `/original` attachment route serves the raw
  bytes for editing. Animated PNG, GIF, WebP, and AVIF, plus SVG with explicit dimensions
  and a viewBox, can be cropped while retaining animation and vector behavior. Animated AVIF
  crops can be as small as 8 × 8 pixels; small AVIF frames use a clean aperture for their
  displayed size (HS2-QRHB5F). Video and unsupported files do not offer Crop, nor do
  append-only provider attachments.
  The server keeps derived image renditions in a disposable cache capped at 128 entries
  and 256 MiB. Cache hits refresh recency; older completed renditions are evicted after
  a new one is published, while the active response retains its bytes. Large renditions
  are served without caching.
  New-ticket attachment evidence follows the same safety policy before a ticket exists:
  users can drop files on the collapsed New ticket launcher, an open project tab, or anywhere
  on the expanded composer. A project-tab drop selects that project and opens its new-ticket
  composer with the files staged there. Users can inspect and remove the staged filenames,
  and cancel to discard the entire pending set. Creation first persists the ticket and then
  uploads each staged file in order. A create failure leaves the draft and evidence available
  to retry; partial upload failures keep the created ticket, continue valid siblings, and
  direct the user to retry failed files from that ticket's Attachments tab. Providers must
  advertise both create and attachment capabilities before the composer accepts evidence.
  The title also accepts leading tag shorthand: `[client] [Needs Review] Fix selection`
  creates `Fix selection` with `client` and `Needs-Review` tags. The client sends the
  original title and renders the authoritative normalized ticket returned by the server,
  keeping Git and external-provider creation behavior identical (HS2-CHZKR5).
  When the selected provider advertises attachment support, each attachment exposes one
  accessible Lucide ellipsis button. Activating it or right-clicking anywhere on the row
  opens the same shared ListItem-based menu for Open, Download, Copy reference,
  host-normalized reveal (Finder, File Explorer, or file manager), and Remove.
  Double-clicking the attachment row remains a direct Open shortcut, while
  activating the ellipsis never opens the file. Upload/removal progress and failures remain visible in the
  attachment panel.
  The row ellipsis, the gallery's More actions button, and right-clicks on rows, gallery
  media, thumbnails, and Markdown attachment references all open and position the menu
  through one shared opener (`wireAttachmentContextMenuOpeners`): rows offer Rename, other
  origins offer Copy path, and every position is clamped to the viewport. The ticket-metadata
  UX demo uses the same opener with fixture effects (HS2-1RQA1E).
  A provider that can add attachments but not edit them (`attachments: true`,
  `attachment_edit: false`, such as GitHub with an assets repository) keeps **Add** and the
  drop zone, while existing attachments are read-only: each name is a link that opens the file
  through the server's attachment route in a new tab, media still opens in the gallery, and the
  row menu, right-click menu, dragging between groups, batch relabelling and purpose, and
  generated video posters are not offered (HS2-HSA64D). A provider that also reports
  `attachment_delete` without `attachment_edit` (Jira, HS2-51ADSG) keeps those read-only links but
  gives each row a reduced menu (ellipsis or right-click) of Download, Copy reference, and
  Remove. Remove deletes through the checkout attachment route. Rename, local open, and reveal
  stay unavailable, and gallery media keeps the browser's own menu. A GitHub assets source advertises
  `attachment_crop` separately: its gallery can crop supported still images and save
  original-space annotations, using a comment revision to surface stale edits. The original
  remains available for re-crop and restore (HS2-KGC823). Editing a GitHub
  connection in the dialog keeps its headlessly configured assets-repository settings.

  The inspector includes a Code Review segment for ticket-associated code history. It
  begins with a server-derived change-evidence summary: unique documentation, test,
  source, and other file counts plus separate counts for newly added and modified existing
  test files. The counts cover only the ticket's own commit runs, so another ticket's
  interleaved commits never add files, and a file that several runs changed opens one diff
  per run (HS2-F10Y9P; rules in `docs/04-core-server-cli.md`).
  The summary is an action that opens a repository-browser-style master/detail
  dialog, with Docs, Tests, Source, and Other views and Git-letter file rows. The summary
  card grows to contain every count and test-change line even in the narrow inspector. It has
  no resting fill, only a hover fill as its action affordance, and a rule separates this
  header area from the first commit (HS2-3F2DZN). The last commit has no closing rule;
  whitespace separates it from the footnotes (HS2-X8XK9D).
  Explicit integration records show final shipping commits and suppress only their
  mapped worker originals; later worker changes remain marked unmerged. If the
  local checkout is behind recorded remote main, a separate notice says to update it
  (HS2-39D5YS).
  It also lists explicit follow-up tickets with a count and qualified links (HS2-2Z11A5).
  Each follow-up uses the inspector's ticket-reference row (the Duplicates list's
  multiline Kerf `ListItem`): the number is the label and the whole title wraps
  below it at every inspector and reader width; an unresolved target is a disabled
  row naming its state (HS2-08EPQM).
  Broken, deleted, or unavailable targets display a diagnostic while the source stays
  readable. A ticket context action opens the shared creation composer as a follow-up;
  successful creation records the relation on its source. The follow-up composer is the
  standard new-ticket form with identical layout; only its title ("Create follow-up to
  <slug>") and the recorded association differ, with no repeated source line in the body
  (HS2-Y4Y7V6).
  Clicking a follow-up or duplicate-target reference opens the target ticket. The
  reference's project id is read on the source ticket's own server: in a remote project
  tab it names that host's checkout and opens in that host's tab, never a tab of another
  server with the same checkout id (HS2-4SPTA4). When that checkout is not open, the shared
  confirmation asks "Open <project> from <host>?", naming the project as the host lists it.
  The same question remains active above the reader through a transition to the
  phone stack and back to a desktop reader (HS2-S9QN5B).
  Open Project opens it as a new tab of the same paired host, with no Remote Project dialog,
  and then opens the ticket there; Cancel opens nothing. A checkout the host does not list
  toasts that the project is not available on that host, and a refused open toasts the
  host's reason (HS2-4JTETR).
  If creation returns a target with `follow_up_link_error`, the client retries
  only the idempotent source-link request and retains the created ticket even
  if repair remains unavailable (HS2-2Z11A5).
  The Follow-Ups header's logical-end action, "Link Existing Ticket as Follow-Up…",
  links a ticket that already exists (HS2-MCGCPQ). It appears in the sidebar and rail
  Inspector and in the modal ticket reader (HS2-NXSMC7), and it shows even when the
  ticket has no follow-ups yet. It opens
  "Link Follow-Up to <slug>". The inspected ticket is the source. The person searches
  every open project for the target with `TicketReferencePicker`, the picker the close
  dialog's duplicate target also uses. The duplicate picker keeps the delivered matches
  and warns when the checkout's response was partial or truncated (HS2-34GBG0).
  Results never include the source. Link Follow-Up
  posts both qualified `@project/connection:native` references to the target checkout's
  idempotent `follow-up-links` route, which `hotsheet-cli link-follow-up` and MCP
  `hotsheet_link_follow_up` also call. Choosing a ticket that is already a follow-up is
  allowed: the dialog says linking again changes nothing, and the toast says the ticket
  was already a follow-up. A refusal stays in the dialog. Success refreshes Code Review.
  For a source whose provider is not Hot Sheet Git, the action stays mounted but
  disabled, and its reason names the provider. In the reader the source is that reader
  frame's ticket: the workspace reader's selected ticket, or a linked reader's own ticket
  in its own project. The dialog renders inside that modal reader, as the change-evidence
  popover does (HS2-EZ10RS), so it opens above the reader and stays interactive. Escape
  closes only the dialog. Success refreshes that frame's Code Review.
  The shared review surface uses 16px between evidence/comparison/history regions, 8px
  within cards and commit/range rows, and 4px for connected headings, icon-label pairs,
  commit body details, and Git ref clusters; fixed graph, action, icon, and row dimensions
  remain explicit geometry (HS2-4Y6SM9).
  The inspector's Code Review panel has no heading of its own, because its tab already names
  it; only the review embedded in the repository popover keeps its Commits heading
  (HS2-E9F1T3). Quiet, unfilled footnotes close the review: "Showing matches from the newest
  2,000 commits." when the history search was truncated (HS2-1VWZ9S), then the configured
  diff tool, "Code reviews open in <tool>.", rather than a label beside the heading
  (HS2-SHV8J7).
  Clicking a file row selects it; only its visible ellipsis or a right-click opens the
  action menu. Platform-additive and range selection permit batch Show Diff and path-copy
  operations, while single-file-only Open and host-native reveal actions are disabled for
  a multi-selection. Show Diff opens the selected file or files in the configured difftool across the complete span from the parent of the
  oldest associated commit through the newest associated commit. A multi-selection is one
  request and one difftool launch: `git difftool --no-prompt <old> <new> -- <paths…>` over
  exactly the selected files, never a `--dir-diff` temporary-copy tree, so the configured
  tool receives each selected file as an ordinary per-file diff from a single git process
  (HS2-J7HQ5E, HS2-TRJ9P7). The server derives
  and revalidates every exact path and the range; a request containing any arbitrary
  browser-supplied file is rejected as a whole. A refused open, whether a commit, a range, or
  Show Diff, is announced in one toast ("Could not open the diff. …") and the panel keeps the
  reason; a failed review read stays inline only (HS2-M4P3QM).
  Classification runs against that committed range (not the browser's working tree) and is configurable through the effective project setting
  `code_review_file_classes`, whose JSON object contains `docs`, `tests`, and `source`
  glob arrays. The defaults recognize `docs/**`, Markdown, conventional test/spec paths,
  and the common `src`, `crates`, `clients`, and `apps` source roots. For example,
  `hotsheet-cli settings set code_review_file_classes '{"docs":["docs/**"],"tests":["**/*.test.*"],"source":["src/**"]}'`
  commits a shared project override; local overrides use `--scope local`.
  The segment lists each matching commit subject, up to two lines of its Markdown-formatted message
  body, abbreviated SHA, and date even when no review tool is configured. A commit that a Git ref
  points at also shows those ref decorations as small labels beside its subject, classified and
  color-coded by kind — the current `HEAD → branch`, other local branches, remote-tracking
  branches, and tags — mirroring `git log --decorate` (HS2-SFJ5TE). Clicking the
  commit summary toggles its complete Markdown body. When the checkout has a Git
  `diff.tool`, each commit has an Open action
  and each adjacent multi-commit run has its own bundle action with explicit oldest/newest
  boundaries. Multiple disjoint runs therefore remain separately reviewable; interleaved
  unrelated commits are never silently included. The inspector tab uses the Lucide
  `message-square-code` icon while individual commit and range actions retain their
  established icons. Commit rows are flush with the review list instead of inheriting
  the component library's native list-item indentation. Loading and launch errors stay in
  the segment and do not replace ticket content or use the foreground project-loading
  indicator. Reader and sidebar presentations render the same `TicketInspector` tab and
  receive the same review result, loading, launch-message, and expanded-commit state; the
  larger reader therefore cannot fall back to an empty, separately implemented panel.
  All discovery, target validation, and process launch remain server-owned.

  The ticket context menu also exposes the server's structured close operation when the
  provider advertises `close` and `close_reasons`. Its pointer anchor remains stable while
  live ticket updates change the menu's available actions (HS2-S1EE53).
  The same menu, including the ticket's More actions entry, copies the ticket ID (slug);
  when several rows are selected it copies their IDs in selection order, one per line,
  even if their providers do not allow updates (HS2-F0XZAX).
  The close dialog records Completed,
  Not planned, Duplicate, or Obsolete rather than approximating those outcomes with a
  status patch or note. Duplicate closure searches only the ticket's project and its
  linked ticket sources (HS2-G0X8KH). It labels each result with the project, excludes the
  exact source identity, and sends the selected canonical target's
  `(project_id, connection_id, native_id)` tuple.
  The server validates that tuple against the source ticket's checkout and persists it as
  `@project/connection:native-id`, so same-slug tickets cannot become ambiguous. The
  inspector resolves the saved identity through an exact ticket lookup rather than
  exposing its internal ID. The forward “Duplicate of” relationship uses the same
  project-plus-slug, title, icon, and full-row action treatment as reverse “Duplicates”
  backlinks. The reverse relationship passes its result count through the shared
  `ListHeader` count contract, matching the neutral count badge used by Notes and
  Attachments. Either row can open its exact target outside the current list filter or
  loaded page. An existing cross-project forward link can still switch projects.
  Checkout-scoped self-reference rejection compares all three identity fields.
  Compatibility provider/store routes identify the underlying ticket by its
  connection/native pair. A canonical ticket lists reverse duplicates from its own linked
  sources. Existing links in sources belonging only to another project appear only as
  forward links. Each backlink includes its project name and slug and opens the exact
  project/connection/native reference. Legacy bare-ULID relationships remain discoverable
  in the current checkout. When a linked source cannot be checked, the inspector shows
  healthy backlinks and names the current project in its partial-result warning. Backlink
  reads skip deleted checkout roots and Git-source directories recreated without an
  HS2 `hotsheet-store.json`. With an older paired server, the client filters reverse
  rows and warnings to the current checkout.

  Attachment references in ticket details use the same owning-ticket context as notes:
  same-ticket references prefer immutable attachment IDs, while
  `attachment:[HS2-…]filename` resolves through that explicitly named ticket.

  AI turn events carry the server event-log cursor through every project WebSocket or long-poll stream.
  The client applies each cursor-addressed turn event once globally, so multiple open
  projects cannot append the same provider-independent assistant output repeatedly.

  Project refresh loads healthy tickets and checkout-scoped corrupt-ticket diagnostics
  independently. Live diagnostics supersede any stale indexed row with the same recovered
  slug, so selecting that visible ticket always opens recovery instead of retrying a doomed
  ticket fetch. The server watcher emits the existing replayable `changed` event even
  when a newly malformed file cannot be reindexed, so this replacement happens through
  the normal long poll without manual reload. A malformed file therefore cannot suppress healthy rows: the workspace
  remains usable and renders each unreadable file as a selectable warning row with the
  recovered slug/id or filename and failure state. Its selected state uses a continuous,
  uniform brand outline through all four rounded corners. Selecting it opens the normal
  inspector region with the complete error, exact file path, a platform-specific reveal
  action, and an **Attempt AI repair** action. Linked-store diagnostics retain
  server-provided store attribution. The local bridge revalidates that exact path against
  authenticated live diagnostics before launching an argument-array OS command. AI repair creates
  an idempotent, high-priority Up Next repair ticket in the affected store with preservation
  and validation instructions. It does not edit the corrupt file immediately. A ticket from
  a newer schema offers reveal plus update guidance, not unsafe automatic downgrade.

  While a project is selected, the browser keeps a cursor-based long poll open through
  the credential-hiding bridge. Ticket create/update/claim/move/delete events and replay
  overflow coalesce into an authoritative project refresh, including reconciliation of
  the selected inspector ticket. Background reconciliation is silent: it does not toggle
  the foreground loading surface. While a metadata select popup is open, ticket refreshes
  are coalesced and deferred until the popup closes, so the application never hides and
  reopens the user's active chooser. The per-project coordinator also closes the drain-tail
  handoff atomically: an invalidation arriving after the current batch empties but before its
  runner settles always starts a successor drain, and every request promise settles only after
  its coalesced authoritative refresh. This prevents a ticket from remaining absent until an
  unrelated search merges it into client state (HS2-SJGRTK). Project switches abort the previous poll. Network failure retries
  with a fresh cursor and bounded exponential backoff without refreshing on every
  failure; the first successful reconnect reconciles once. The long poll is the tickets
  channel's (docs/40 §40.16); HS2-S17XGB removed the client's legacy `/ws/poll` stream.
  Activity/presence events are deliberately outside this ticket-refresh lifecycle.

  The default `Queue` view is the active working set and intentionally excludes both
  Backlog and every terminal/archive status. Backlog and Archive are disjoint explicit
  views with counts derived from those same predicates. The new-ticket composer is
  available in Queue and Backlog but hidden in Archive; creation from Backlog defaults
  the new ticket to backlog status. A persistent Web Awesome dialog host opens from the
  live New ticket trigger with native modality, focus confinement, topmost Escape ordering,
  and trigger restoration. Nested selects consume their own Escape first, backdrop clicks
  do not dismiss the composer, and an in-flight create vetoes dismissal. Cancel/Escape
  reset drafts only after native hide completes; project disposal still clears staged work,
  while successful creation moves focus into the new ticket's Details editor. Relaunch
  restores saved draft fields and staged evidence but starts the composer closed, preventing
  remembered projects from racing modal show/hide while the initial project set loads.
  Returning to an opened project restores its parked composer after refresh, including a
  delayed refresh. Session writes preserve that pending open intent; a newer open, cancel,
  or reset supersedes the parked surface (HS2-40JX5Q).
  Deferred composer opening, restoration, and attachment-staging callbacks focus the title only
  when another composer control does not already own focus. A later Details or metadata edit
  keeps its focus and keystrokes; closing/resetting and opening again can focus the new title
  normally (HS2-2QR67T).
  Browsers keep staged file bytes in origin-scoped IndexedDB. The existing `blob` field stores
  ArrayBuffer bytes with filename, MIME type, modification time and size, avoiding WebKit's
  Blob/File write failure on insecure LAN origins (HS2-2HF3H4). Existing Blob/File records remain
  readable without a database reset; older readers also accept the new byte payload. Invalid
  records remain unresolved recovery references rather than being silently deleted.
  In-process writes and removals keep arrival order per scoped file, including byte preparation,
  so a delayed save cannot restore a cancelled file or overwrite a newer edit. Other files remain
  independent, and a failed save does not prevent a later removal or retry (HS2-2HF3H4).
  Browser staged records that nothing references any more are collected with proven ownership
  (HS2-9J99CX). Database version 2 adds an owner record per open tab, guarded by that tab's Web
  Lock, and a mark per unreferenced record. A tab owns a key in the same IndexedDB transaction
  that saves, restores or removes its bytes, and owns it again under a fresh lock after a
  back/forward cache restore. Already-open builds that request version 1 can no longer write
  records, so their files stay attached in memory with the existing unsaved warning until reload.
  Once per page load, after project restore, one tab at a time collects: a record is kept while
  any saved project session (by attachment id, any project or kind) or any owner whose lock is
  held or queued references it. An unreferenced record is first marked; a later collection that
  proves it unreferenced again at least 24 hours after the mark deletes it, and a reference in
  between clears the mark. The wait only absorbs cross-tab storage propagation and restore
  races; it never authorizes deletion alone. An owner is gone only when the lock manager no
  longer holds its lock, never through a timeout; an owner whose lock was refused is never
  presumed gone. A malformed, partial or unknown-version session or owner record, an unreadable
  store, or a context without Web Locks (an insecure LAN origin) collects nothing. Keys that are
  not composer or reopen draft keys, and sessions of forgotten projects that remain stored, stay
  protected (HS2-DZEKR6). The collector runs only inside the browser that owns the origin's storage, so there
  is no headless path. Desktop app-data records use the same lifecycle
  (`clients/web/src/draft-file-collection.ts`) through a native adapter (HS2-K17CD0): owners are
  bridge processes recorded in a versioned SQLite index whose write transaction excludes every
  other bridge process, and an owner is gone only when neither its bridge nor its desktop shell
  process exists. Its census reads every saved preference record; a record filed under another
  key, an unreadable record, and a temporary left by a live, unknown or crashed writer (an
  interrupted save) block that collection as well. The desktop bridge applies the same mark,
  24-hour wait and revalidated deletion once per page load and through a headless
  `local-host --collect-desktop-draft-files <directory>` path that runs the same transaction
  (HS2-RR4PMF, [desktop guide](tauri-desktop.md)). It sweeps only `draft-files-v2`, which
  pre-ownership builds never read or write; their `draft-files-v1` records are restored and
  removed but never collected, so an older build running beside a newer one keeps every draft it
  holds (HS2-ZK9RAG).
  The packaged desktop app keeps
  them in private native app-data records so a relaunch on a new bridge port restores them
  too ([desktop guide](tauri-desktop.md), HS2-791W19). A staged file whose recovery copy fails
  to save stays attached and is retried on the next change; one that cannot be read on restore
  keeps its reference for the next reopen. The existing attachment warning reports both.
  Reopening during the exit keeps the draft and its active attachment staging. Create stays
  disabled until all retained staging operations settle, regardless of response order. A completed
  Cancel discards its draft and its earlier replies do not block Create in a new draft (HS2-CWRM4V).
  Its expanded first row keeps the title beside the
  category and an immediately trailing **destination control** (HS2-SMH0K5): an icon toggle for
  the shown destination, a star for **Up Next** or the Backlog clock for **Backlog**, with a
  _Choose Destination_ menu of the two. Up Next creates the ticket directly in Up Next (and
  therefore active Not Started); Backlog creates it in Backlog instead of Not Started; with the
  toggle off it is created Not Started. Choosing a destination in the menu turns it on and the
  other off, so the two are never both set; the toggle then turns the shown destination off and
  on again. With neither on, the toggle shows the last destination chosen in this page session
  (Up Next at first). A fresh draft opened from the Backlog view starts in Backlog. A source
  without Up Next disables the Up Next choice, and the toggle while it shows Up Next, with its
  reason (HS2-Y32T8A). Kerf's outlined (`secondary`) icon-only `SplitButton`, bordered like the
  category select beside it (HS2-BYSAKP), joins the pressed toggle and the
  separate named options button. `PopupMenu` returns focus to the options button after a choice
  or Escape (HS2-9A4ABT, KF-MC9HXC). A second row holds a **Priority** select (Default
  unless changed). Both choices persist with the draft and reset after creation (HS2-V72HCC). A full-width
  Details textarea follows on its own row, starts one text line tall, and resizes vertically.
  On touch screens (a coarse primary pointer), which draw no resize grip, it and every other
  app textarea (details editor, notes, note replies, blocked reason, conflict merges, command
  settings, and the not-working note) instead grows with its content from its
  minimum height and shrinks when cleared; its dialog or panel scrolls to keep the actions
  reachable, and stored desktop editor heights do not apply. Browsers without
  `field-sizing` keep the grip (HS2-6PC150). The Inspector and reader Details editor, which
  replaces its rendered preview in place, also sizes to its text with a mouse. It opens at
  the height of its text, with a one-line (48 px) minimum, on a first open, after a reload, and
  after a restored or merged recovery copy. It grows as the user types, so the Inspector stays the
  one scroll owner. It keeps the vertical grip, and a height the user dragged still wins
  (HS2-VMZST8). On touch screens every native text field is also
  set at 16 px or larger (`--hs-touch-field-min-font-size`), because iOS zooms the page into a
  focused field below that size: the Details textarea, the details editor source, the tag input,
  the attachment batch label editor, and the repository search
  field. A mouse keeps the compact type (HS2-8JPRRC). The not-working note is floored the same
  way, and a touch-phone browser test walks every UX demo to keep every editable text field at
  16 px or larger; read-only fields (the terminal copy view) and Web Awesome's hidden form-value
  mirrors never take keyboard focus and keep their compact size (HS2-JDXSND).
  Fields the composed app renders only after an interaction (the project dialog, phone sidebar and
  inspector overlays, search, new ticket, add view, inspector note/tag/blocked-reason editors, the
  terminal drawer, and settings) are audited the same way on a touch phone and a touch tablet; the
  terminal Paste sheet's editable field keeps 16 px on a touch tablet wider than 640 px (HS2-R2H1BA). With saved commands and views, the populated command editor
  (label, type, command, confirmation, and icon search), the git source connection form, and the
  saved-view and terminal rename fields keep 16 px on a touch tablet too (HS2-NYGR2Q). The same
  populated walk also runs on a 390 px touch phone and covers Settings → AI tools with installed
  providers and its "Other…" model identifier field, the GitHub, GitLab, and Jira connection forms,
  and the repository setup remote URL field (HS2-ME1XBC). Projects have no rename field, and the
  repository commit comparison has no text inputs (its A/B sides are buttons).
  The form uses 16 px between sibling regions, 8 px within metadata/evidence/action groups,
  and 4 px for connected labels and icon details (HS2-4Y6SM9).
  The footer names the ticket source the new ticket is created in. When the project has two
  or more sources that can create tickets, that text becomes a compact source Select
  ("Creating in [source]") listing only the writable sources; read-only sources are never
  offered. It preselects the source this project most recently created a ticket in, else
  the default source. The remembered source is per project and in memory only — never
  persisted, so a reload, a new session, or another device starts at the default — and a
  pick that is cancelled is not remembered. The create request names the chosen source with
  `?source=<connection-id>`, and attachment staging follows that source's capabilities. A
  project with a single writable source keeps the plain "Creating in" label. It uses the
  checkout's default routing when that source is the default and explicitly names an
  alternate source when the default cannot create tickets (HS2-NZMJBJ, HS2-FXN0EZ).
  When the selected source differs from the project default, a warning-toned Kerf
  `StateBanner` at the top of the dialog names the selected destination and the default
  source. It updates as the selection changes and remains visible when the last-used source
  is preselected on reopening; selecting the default removes it (HS2-FXN0EZ).
  Files staged while a source that takes attachments is selected are never silently dropped
  or uploaded just to fail: switching to a source whose capabilities report
  `attachments: false` keeps them listed, disables **Create ticket**, and explains that the
  named source does not support attachments, so the user removes the staged files (per file,
  or **Remove all** in the attachments header) or chooses a source that supports them.
  Switching back restores the drop zone and the same staged files, and the create action
  re-checks the rule so an Enter or programmatic submit is refused with the same
  explanation, which the next source switch clears (HS2-8HHHK3). A GitHub source with an
  assets repository reports `attachments: true`, so staged files upload to it after creation
  with no composer change (HS2-HSA64D).
  Its chosen height is a device-local preference. The live textarea is morph-protected so a
  controlled-value rerender cannot replace the browser-resized element, while
  cancellation/reopening and later new-ticket sessions restore the persisted height.
  Switching among Queue, Backlog, and Archive requests a bounded compact page scoped to that
  collection before pagination; it never fetches full ticket bodies or filters an arbitrary
  mixed-status page in the browser. The selected sidebar item commits immediately while the
  workspace reports that exact view as loading until its request resolves. Only a successful
  response may present authoritative “No tickets in…” feedback; a failed request names the
  view it could not load instead. The loader also accepts the legacy bare ticket-array response
  from compatible older servers, treating it as one complete page while pagination deployments converge.
  collection refresh reconciles the first progressive row tranche. Counts render within
  that same selectable item rather than outside its selected background. Large views initially
  render 40 rows, continue in idle chunks, and expose an explicit continuation control when
  the selected collection exceeds the server page size.
  Column presentation leaves idle TicketRows borderless, including the wide
  single-column Backlog and Archive boards, while selection supplies the rounded blue
  outline. Pointer preview never changes the row fill: a quiet temporary blue outline
  marks the hovered row instead.
  The composer owns its bottom spacing; while it is rendered, both list and edge-to-edge
  board workspaces remove their otherwise-normal top inset so only one vertical gap is
  present. Composer-free views retain the workspace inset. Likewise, inspector tabs own
  the gap above their content instead of stacking it with content padding.

  Ticket selection follows the native HS1 interaction model in both presentations:
  plain click replaces the selection, Command/Ctrl-click toggles one ticket, and
  Shift-click selects a contiguous range. Board ranges are deliberately column-local;
  Shift-clicking into another column becomes a single selection. Clicking unused list
  or column space clears the selection. A plain click on the one already-selected,
  fully loaded ticket is a no-op; when an inspector editor owns focus, that click also
  leaves the editor focused instead of triggering a redundant blur/refetch cycle.
  Modifier clicks and unloaded selections still follow their normal selection paths.
  Selection identifies each ticket by its source-qualified id, never the bare slug, so two
  linked sources whose tickets share a slug select, bulk-edit, open context menus, drag,
  and restore from the saved session independently (HS2-0SB96H). A session saved before
  this keyed selection by slug; such a slug restores only when one live row carries it.
  Single-ticket edits, undo and redo, the row's Up Next star and a one-card board drop
  also address the ticket by its source-qualified id (HS2-1QXSGE).
  Row motion, the focus return after a reader closes, and a long title's expanded
  state match the row's `data-ticket-key` the same way (HS2-XQH0MD).
  Attachment adds, menus and links route by the qualified id too: a shared slug's
  attachment URLs name the ticket by its qualified id (the server rejects the ambiguous
  slug; a unique slug keeps its slug URL), and `attachment:[SLUG]name` naming a shared
  slug resolves to the referencing ticket's own source before any other (HS2-RCPSV6).
  Every selected row uses the same blue border
  and background component state in list and column layouts. The inspector remains
  available in both layouts: it shows ticket details only for exactly one selection,
  otherwise showing the HS1-style zero- or multi-selection guidance placeholder. The
  zero-selection placeholder keeps its close toolbar visually open to the guidance
  area without an unnecessary divider; transitional loading and multi-selection
  placeholders retain their intentional toolbar separator.
  The main toolbar's star applies the same bulk Up Next toggle as the row menu, while
  its ellipsis opens that shared menu without duplicating the star action; both disable
  with no selection or unsupported providers. An eligible ticket row menu places Toggle
  Up Next first in its opening action section, before Open ticket and Copy ticket IDs
  (HS2-R3ZS3V). After a successful status mutation, any
  ticket no longer present in Queue, Backlog, or Archive is removed from selection, and
  a hidden single-ticket inspector is cleared.
  The compact sort is a caret-free icon `PopupMenu` whose rows are radio items, the
  current sort checked. Choosing any row, the checked one included, runs one sort
  command shared with the narrow More menu: a new key takes its default direction and
  the current key reverses (HS2-BV9PCH). The trigger hands its focus ring to its
  enclosing outline control group (`focusRingOwner="group"`, KF-MV6ZJN), so exactly one
  true-pill ring follows the 44px group (HS2-M1DF1D, HS2-W62C47). The ring steps aside
  while the menu shows focus, and Escape or a choice returns focus to the trigger.
  When the center column contracts around an open sidebar/inspector or at 200% zoom,
  every control removed from the toolbar remains available from its keyboard- and
  touch-operable overflow menu. Utility actions relocate first, followed by sort,
  search, and finally the view switcher. The overflow uses the same action/state
  contracts as the visible controls; opening Search temporarily gives the narrow
  toolbar to the editable field so it remains focused and contained.

  Workspace chrome preferences are device-local browser state. The client restores the
  last view mode, sort field and direction, project-sidebar and inspector visibility,
  outer project-command expansion, each named command group's independent per-project
  collapsed state, and independently clamped sidebar/inspector widths
  across reloads. Missing, partial, malformed, or unknown enum values fall back per
  field to safe defaults rather than preventing project open. Selecting a ticket still
  reopens the inspector and persists that explicit state transition. List or column mode
  remains selected while visiting the cross-project terminal dashboard. Ticket references
  in details or notes open layered readers without changing the workspace view at all.
  Status, priority, and title sorts use most-recently-updated first as their secondary
  order, regardless of the selected primary direction; exact remaining ties use the
  stable ticket slug. Updated-date sorting continues to follow its selected direction.

- **Rust shell + web UI, no embedded core.** The Rust shell's job on the server
  front is to **launch and supervise the local `hotsheet-server`** (spawn it
  detached if `instance.json` shows none, watch its health) — not to run the core
  in-process. The web UI talks HTTP/WS to that server exactly like the remote case.
  Remote projects use the Rust-side mTLS proxy already designed and scaffolded in
  HS1 (§112.5.1 — a loopback proxy that presents the device cert, sidestepping
  every WebView's broken client-cert handling).
- **UI framework: Kerf (`kerfjs`)** (maintainer, 2026-08-22 — revises the earlier
  "small mainstream framework / not kerf" lean). The web UI uses **Kerf**, the
  maintainer's own fine-grained-signals + JSX framework (~12 KB, no vDOM, no
  compiler): `signal`/`array-signal` for live WS-driven ticket lists, `ref`/`scope`
  for imperative widgets like the xterm terminal, tree-shakable list virtualization
  (kerf 4.2), and a planned tree-shakable router. Since HS1 the framework has matured
  into a published, well-tested v4 — so the "don't re-hand-roll a runtime" concern
  that pointed away from it no longer applies, and dogfooding HS2 on kerf keeps the
  whole self-hosting loop (agents included — kerf ships an AI skill + `llms.txt`) in
  tooling the maintainer owns. Client-local, revisitable, and it does not affect the
  service. (Standing caveat: single-maintainer bus factor, mitigated by it being
  dogfooded by that same maintainer.)
- **Component library: Web Awesome Core on top of Kerf** (validated 2026-08-25).
  Kerf owns state, routing, lists, API resources, and delegation; framework-neutral
  Web Awesome custom elements own accessible controls, dialogs, drawers, menus, and
  related UI primitives. Components are pinned npm dependencies, cherry-picked, and
  bundled locally for offline Tauri use. The executable spike in
  `spikes/kerf-webawesome/` proves custom-element identity, value, and focus survive
  Kerf morphs; theme tokens work; lifecycle events delegate; and the production
  bundle makes no external requests. Web Awesome 3.11 form controls emit host-level
  standard `input` / `change` events—not `wa-input` / `wa-change`; component lifecycle
  events retain names such as `wa-show` / `wa-hide`.
- **Iconography: Lucide only** (maintainer, 2026-08-26). Decorative and symbolic
  UI never uses emoji or font glyphs as stand-in icons. All clients share the Lucide
  metaphor and render official Lucide assets through a platform-appropriate shared
  component. Adjacent text owns accessibility meaning; icon-only controls have an
  explicit accessible name. Ask before choosing when multiple Lucide metaphors are
  materially plausible.
- **Platforms:** macOS primary; Linux/Windows via the same Tauri pipeline as HS1
  (best-effort, community-tested).
  Kerf UI components are configured, never styled by application CSS; when Kerf lacks a
  prop, token, or component, it is added to Kerf rather than overridden (HS2-AD9WRF, see
  [`docs/ux-components.md`](ux-components.md) "Kerf UI doctor baseline").

## 6.4 Native SwiftUI client (macOS + iOS)

- **Native API client** talking HTTP/WS to a `hotsheet-server` — **not** an
  embedded-core app. No `uniffi` bindings are needed (they were only for the retired
  embedded-core plan).
- The [shared client-state reducer evaluation](25-client-state-boundaries.md#shared-rust-reducer-evaluation-hs2-ej7nwh-2026-10-21)
  keeps client transitions in each platform for now. Portable fixtures provide
  parity without adding Rust bindings or embedding server authority.
- **Why native (not just Tauri on iOS):** a first-class iOS experience — real
  navigation, share sheet, notifications, widgets — and macOS menu-bar integration.
  The identical domain behavior across surfaces comes from every surface talking to
  the _same server_, not from sharing a linked library.
- **macOS:** auto-starts + supervises the local server (like Tauri, §6.3).
- **iOS is remote-first — and structurally so.** A phone can't run an independent
  background server (iOS background-execution limits), and it rarely hosts the git
  repos or drives AI tools anyway. Its job is to view/triage tickets and answer
  permission prompts against a server running on a Mac — the **remote-server** path
  (mTLS, QR pairing — §112.6). There is no local-server-on-iOS mode. See
  [08-distributed-and-remote.md](08-distributed-and-remote.md).
- **Terminals/AI-drive on mobile:** out of first scope. Mobile watches and
  triages; driving AI tools stays on the desktop/server. Answering permission
  prompts and reading busy state _do_ work on mobile (they're just API events).

## 6.5 Android (last)

A Kotlin/Compose **API client** (HTTP/WS), fourth and last in the sequence. Like
iOS it's a pure server consumer — no core embedding, no JNI bridge needed. Only a
view layer is new work.

## 6.6 What every client must render (feature floor for v1)

- Bullet-list ticket entry + the list/column views, categories, priorities, the
  7 statuses, up_next, tags, notes, attachments.
- Live updates over WebSocket (index changes, claims, busy state).
- The AI-drive surface: launch/trigger a tool, the **permission popup**, the
  **busy indicator**, the connection count.
- Multi-project tabs (local + remote), with pointer drag reordering, remembered
  device-local project order, and an accessible per-project Up Next count. The count
  is omitted at zero, shows its exact value through 99, and renders `99+` above that
  while retaining the full count for assistive technology. A live ticket claim on the tab’s host turns
  the yellow count circle into a half-speed rotating activity ring split into one segment per
  simultaneous active claim on the tab’s serving host; claims marked remote do not add
  segments (HS2-J5HH6J). Legacy claims with unknown origin retain their prior count.
  Overall activity totals and Up Next remain cross-host. The ring is capped at 8 drawn
  segments for legibility; the accessible label still reports the true host-scoped active
  count, while the center label always projects the Up Next count
  (so it can read `0` while work is active); the ring's segment count is the only axis that
  tracks active claims (HS2-3TGYER). The whole ring `<svg>` rotates, never a shape inside it,
  because WebKit composites only the former; an animated SVG shape repainted every frame and
  kept an idle Safari web app busy for as long as a claim was live (HS2-GFZYCZ). Each open project's replay-safe WebSocket-first stream
  reconciles those cached rows after ticket, claim, renew, and release events even when the
  project is not selected; the indicator never waits for a tab activation to become current.
  Because lease expiry is a passage of time rather than a server mutation, the client also
  decrements the known aggregate at the expiry boundary and immediately requests an authoritative
  background snapshot (HS2-MV7S1Y). The wake-up delay is clamped to the longest delay `setTimeout`
  honors (about 24.8 days): a lease further out would otherwise wrap the timer to an immediate
  wake-up and spin a tight refresh loop, so a clamped wake-up re-checks the expiry and
  reschedules without refreshing (HS2-43Z35K). A
  closeable local tab's empty trailing reserve subtracts
  the selector gap already present beside the label, keeping that label geometrically
  centered in the complete pill rather than balancing the close control twice.
- Search (FTS) and filtered views.

Closing a project tab always requires confirmation, including when no live resources are
running (Project Settings → **Close Project…** enters the same flow, HS2-C7GMQN); the empty-resource form is compact, names the destructive action directly, and
does not present the absence of running resources as a warning.
When resources are running, the dialog's warning summary is its accessible description;
the empty-resource confirmation has no description reference (HS2-1E6HE7).
Once the project closes, the client tells the server with `POST …/close?client=<tab id>`, the
same per-tab id that tags its change stream. The server can then stop hosting stores that no
open project needs ([04-core-server-cli.md](04-core-server-cli.md), HS2-ARJ9J1). The call is
best-effort; if it fails, the unhost happens after the lease lapses and the grace period.
The close flow first inventories live terminals and AI chats. When any are running, the
confirmation dialog uses the shared menu navigation to select an item and
shows either its live, read-only terminal renderer or the exact shared `AIConversation`
in a live read-only mode. The chat preview carries the complete retained messages,
activity, usage, progress, and error state without exposing its composer or Save action;
provider/model/effort context remains visible. Stable per-resource preview identities and
the absence of an unused asynchronous terminal-snapshot rewrite prevent terminal/chat
remounts from leaving duplicated or ghosted transcript content in the wide dialog. The
dialog uses 24px detail/terminal insets, 16px warning and consequence regions, 8px resource-pane
and action spacing, and gapless adjacent resource rows; constrained layouts use a 16px preview
inset and 8px viewport gutter while preserving all preview/control geometry (HS2-4Y6SM9).
The footer leads with **Cancel**, followed by a flexible Kerf `Spacer`, so the keep/stop decisions
stay grouped on the trailing edge; the ticket close dialog uses the same Cancel-leading footer
(HS2-0DHVGK). **Keep Running** removes only the local project tab. Reopening the project reconciles
eligible drawer Chat, Drive, and resumed-saved-chat connection ids from the server into
their original AI-chat tabs, including provider, model, effort, busy, action, and session
state (HS2-D34C2V). The machine server's connection list spans every checkout on the machine, so
a project keeps only the connections registered to its own checkout root or to one of its
ticket stores; another project's drawer chats, saved chats, and running sessions never appear
in its drawer, sidebar drive state, or close dialog (HS2-6GHSCY, HS2-5AGPWE). Transcript state
already received in the same app window remains keyed
to that connection and returns with the tab; after an app or server restart, validated
device-local transcript state is paired with the latest durable provider session and returns
with the reconstructed tab (HS2-YHQCS2). **Stop & Close** explicitly deletes
every listed terminal and AI connection before removing the tab. Cancel and switching
away from a borrowed terminal preview make the surviving interactive drawer terminal
reclaim its fitted geometry after the preview disconnects. Cancel and native dialog
dismissal preserve both the project and all resources. Multi-tab close actions
apply the same decision project by project instead of silently terminating background
work.

The web client implements the permission portion of that floor for Claude and
Codex. An open project follows the host's checkout-bound `permissions` topic when
supported, including while hidden (HS2-5K3XFW). Machine-scope, ambiguous and unowned
prompts arrive on the host's `machine_permissions` topic, which resends after a reconnect
(HS2-5Z8HY5, docs/40 §40.8). Older peers without those topics use the existing replay-safe
change stream. An ask triggers
one fetch of that project's authenticated permission and connection state. That
list is machine-wide, so each project keeps only the requests whose identity names it: its
checkout permission identity (`checkout:<id>`), id, root, or store, from the request or its
connection. A project tab's bell counts only those requests, so a request pending in one
project, selected or not, badges that tab alone (HS2-H8TDMP). On a phone, where the
tabs become the Project select, the same per-project count shows there (HS2-90JEXX). The
closed select shows the selected project's bell and count beside its name, and its accessible
name adds the selected option's, e.g. "Project: beta — 2 pending notifications" (HS2-NSJ884). Each option
with pending requests shows its count as a trailing warning choice badge with the bell glyph
(Kerf `SelectChoice` `badge`, `KF-CVW76R`); the visible label stays the project name, and the
option's accessible name spells the count, e.g. "beta — 2 pending notifications" (HS2-49NJRA).
An option that also needs attention keeps the attention icon and words and its accessible name
names both states.

A request that names no open project, because it has no identity, comes from an unregistered
terminal (`unregistered:<path>`), or names a checkout that is not open here, belongs to its
machine rather than to any project (HS2-VA5MGY, choice A). It is listed once per machine:
local tabs share "This machine", and a remote machine's tabs share that machine, labelled with
its name. Its card's project pill names the machine, and its rule-owner line reads "Not in an
open project: <identity>". It badges no project tab or phone Project select option. The toolbar
bell, the Notifications view, and the Notifications sidebar counts list it once in every
project, beside that project's own requests. The first open tab on that machine carries it only
to route the answer, so answering posts once. The request moves to the next tab when that tab
closes, and it is dropped when the machine has no open tab. A failed read of one tab keeps it
listed. No project's Auto-allow or Auto-deny decides it, because it belongs to no project; a
person answers it, as for an orchestrator card. A `permission_resolved` event clears it by its
machine key. A
replayable `permission_resolved` event triggers the same reconciliation, so decisions made
by another client or transport become history entries instead of silently disappearing;
empty-action generic requests such as `ToolSearch` follow the same lifecycle. That
event corrects a provisional external-history entry if an empty permission-list refresh
arrives first, so a known Allow or Deny decision is preserved (HS2-314DYB). That
authoritative resolution immediately removes the popup even while this client's Allow or
Deny HTTP response is still in flight; a delayed response is idempotent and cannot
resurrect or duplicate the resolved request. A `permission_rules_changed` event marks that
project's remembered answers stale; a shown Settings → Permissions list refetches them once,
including when the change lands while an earlier fetch is in flight, and nothing polls (HS2-KYK1S7).
The browser's API-consumer permission decision workflow (HS2-GGJ57M) owns grouped
optimistic answers, send outcomes, 404 cleanup, retry state, request
reconciliation, and remembered-rule freshness. It removes pending requests for
projects that have closed on a full refresh. The browser adapter owns local
storage, countdown text, window lifecycle, dialogs, and popup rendering; the
server still decides whether a permission or remembered rule is accepted.
When a remembered approval has suspected secret spans (HS2-5ZRSJW), the confirmation
shows each labeled span, highlighted with Kerf `Mark` in its quiet state and wrapping a
long unbroken value inside the card (HS2-GPAHY2), with an independent Use/Remove toggle
whose `aria-pressed` reads `true` or `false` (HS2-JP6SE3). The initial match is
still exact. Selecting spans drafts a bounded template from those UTF-16 offsets;
the person can inspect and edit it, remove individual spans, or return to exact before
confirming. The server validates the final pattern, and merely displaying or selecting
a suggestion never answers the pending request.
The settings view uses a Kerf ListHeader for the Remembered answers section and previews
the three most recently remembered answers, newest first. A centered, bordered secondary pill
button, matching Load more tickets, opens the searchable dialog by pointer or keyboard
(HS2-Q6GKWQ, HS2-CSBW35). The dialog starts with 100 answers in a bounded scrolling list
and loads another 100 on request, still newest first (HS2-988X4X).
Legacy Answers lists linked Git sources separately. Opening one source shows its answer count
without revealing action text. Confirmation discards that source's old answers for every linked
project; future actions need fresh approval. Cancel leaves the encrypted vault unchanged
(HS2-AFSF4X). The discard confirmation stays shown while the remembered-answer list refreshes:
the refresh waits out older loads and reports a failure or lock after the confirmation, and a
later automatic or list-only Retry refresh keeps it, as for a batch edit (HS2-JRBFSN).
Search sits above two equal-width segmented controls that filter the dialog by Persistent or
Session and by Allow or Disallow, defaulting to Persistent and Allow. The controls stack at
phone width. Session includes chat-only answers, whose exact lifetime remains in their row.
Filters combine with search before batching; changing one resets the visible window to 100
and keeps the query and selection across views. Both dialog and preview rows retain the
decision, lifetime, and exact match label so each rule is independently reviewable; the
duplicate result-count line is absent (HS2-CA5MSD).
Preview and dialog answers use the same compact ListItem layout with the decision shield in
its leading icon slot. Each row shows its exact action, tool, AI-session reach, decision,
lifetime, and match type. Rows have no menu of their own; the selection menu below offers Copy,
Edit Match, and Delete, and double-click opens the editor. Checkout-owned rows name the code project and path in preview, full dialog,
and editor. Legacy source-scoped rows identify the original ticket source instead of implying
project-wide approval; the confirmation card likewise distinguishes code-project, legacy, and
unknown owners (HS2-7T5GPN).
A patterned row shows
its reviewed expression; a person can replace it or restore exact matching. An action that cannot be decrypted shows
an unavailable state so it can be revoked and reviewed on its next request. The permission
prompt keeps the real command readable; choosing a remembered scope opens a separate review
of the exact action, editable match type, example, warning, and rule reach before confirmation.
Selecting an action span and inserting a placeholder is supported; constrained regex is
also available with server validation. The optional Bash name selector and
short fingerprint label have been removed (HS2-CA5MSD). The
preview and dialog rows are the shared selectable settings rows (HS2-JK2XD0, HS2-KEMJYW): plain
click selects one, Command/Ctrl-click toggles a row, Shift-click selects the range from the last
clicked row, and Command/Ctrl-A while focused in a list adds its visible rows. Kerf paints a
selected row. A row busy with a change is disabled and cannot be selected. Search and filter changes keep
selected keys but reset the range anchor; Load more extends the rows eligible for select-all.
Show all opens the dialog at any nonzero answer count and carries preview selection into it.
Each surface has one selection menu for the selected rows, with Copy Selected Actions,
Edit Match for one selected row, Allow Selected, Deny Selected, Delete Selected, and
project-wide duration changes. Right-click, Shift+F10 or the context-menu key on a row opens it
on either surface; for the preview the workspace toolbar's "…" (More Actions for Selected
Answers) opens it too, and the modal all-answers dialog has the same "…" in its own header with
its selected count and Clear. The preview has no in-page count, Clear or "…" (HS2-KEMJYW).
Copy joins selected exact actions in newest-first order; Delete confirms the whole selection.
Right-clicking an unselected row selects it first, while right-clicking an already selected row
keeps the multi-selection. An answer deleted here or elsewhere, or pushed out of the three
recent answers, leaves the selection. Chat-only answers have no duration change. Inline overflow, trash,
and duration buttons are absent (HS2-1Q8EF7, HS2-ZVP9CB, HS2-X4ES6Z, HS2-QFWSEF,
HS2-PMZG5Y).
Denied answers have a distinct background in both views, set through the row's public resting
and hover tokens; Kerf's selected paint and focus ring replace it on a selected or focused row
(HS2-7Q3K4P, HS2-KEMJYW). Its search field has
an accessible name and a Filter placeholder without a separate visible label
(HS2-4HTTMK); search covers only
the visible tool, exact action, project, reach, and lifetime. Search resets the visible window to 100 answers;
add/revoke updates clamp that window.
There is no separate count/sort line or page footer (HS2-M97DKR, HS2-988X4X). Closing
the dialog or switching projects resets its search, visible window, and selection (HS2-16XPHH,
HS2-C057G5). A selection may span loaded batches and mix decisions and lifetimes. Allow selected
and Deny selected change only the answer, while Delete selected asks for confirmation.
Each project-wide answer in the preview shows its saved decision and either Persistent or
Session (until restart); the filtered dialog conveys those states through its controls.
The toolbar Set Persistent/Session action
names the target duration so it cannot be mistaken for the current one (HS2-BTPTWK);
chat-scoped answers keep their connection lifetime.
The effective duration updates in both lists after a successful server write, and a
failed edit leaves the displayed duration intact (HS2-V95VEB).
After a batch the dialog refreshes from the server, summarizes successes and failures,
and keeps failed rows selected for retry. The refresh waits out any list load that started
before the batch and reports its outcome after the batch summary rather than replacing it: a
failed refresh keeps the last good list and offers a list-only Retry that never resubmits an
edit, and a later automatic or Retry refresh keeps the summary while it is still shown
(HS2-HBAEMM).
A `permission_asked` event also refreshes terminal connection state; the client derives
the refreshed snapshot before publishing it and skips an unchanged snapshot, so a prompt
does not cause extra whole-app render passes (HS2-2RN05B).
For an externally launched interactive Claude session, that event is emitted only from
Claude Code's `PermissionRequest` hook after its native modes and allow/deny/ask rules
determine that a dialog is actually required. Ordinary reads and other inherently or
previously allowed operations therefore remain silent in Hot Sheet, matching the
terminal session instead of presenting advisory-looking prompts (HS2-N4R6F3).
The local Allow/Deny path has the same immediate behavior: it optimistically removes the
request and records the presumed decision before awaiting transport. Only a communication
failure rolls that history back and restores the popup with an inline error, so network
latency never invites repeated clicks.
There is no permission polling timer (HS2-NKCXW4). Permission events and stream resyncs
refresh only the project that emitted them; overlapping refreshes coalesce repeated
project requests without dropping another project's pending reconciliation (HS2-EKATJK).
Startup can still reconcile every open project. Besides those events, permission state
reconciles only when a project's change stream (re)establishes continuity: its first
handshake, a fresh handshake after an outage, or an overflowed replay. A missed event is
therefore repaired by the reconnect that follows the outage that hid it, while an idle
workspace issues no permission or connection requests at all. Failed stream requests,
including authentication or protocol errors, back off without triggering a reconciliation,
so they cannot turn into a request loop. A reconnect after an outage also refreshes the
project's drive connections. If one project's permission endpoint is unavailable, its
unverified prompt disappears without recording a decision; other projects still reconcile,
and a live request returns at that project's next reconnect or permission event
(HS2-4M6H99). The main segmented control
reflects only the selected project's pending count, while every project tab keeps its own badge. The
count is Kerf's choice corner badge in the up-next fill with its paired dark text in both color
schemes (`badgePalette`, KF-WP2BJJ, HS2-ZV6P0D); a non-modal
popup can still surface an urgent request even when another project is selected. When a
phone-width project sidebar is open, the permission popup stays above the sidebar, fits
inside the viewport, and keeps its identity, command, and decision controls reachable;
the top-layer popup scrolls within the viewport if vertical space is short. Its rounded dialog
paints the shadow outside the scrollport, so the lower corners stay smooth (HS2-Y1HN0D,
HS2-Q3R273). When a
desktop workspace narrows to phone width, the Notifications navigation becomes an overlay;
after its slide completes, both the pending card and any live popup keep their decision
controls inside the viewport, and the navigation remains reachable through the sidebar
button (HS2-M8GNT7). The shell's permission popup is a manual popover that the shared top-layer
watcher opens, so it paints in the browser top layer above the Workbench's main-pane clip, an open
or maximized terminal drawer, and the rails; its decision controls stay hit-testable over the
drawer. It keeps its placement at the top-right of the main column through CSS anchor positioning
(`anchor-name: --app-shell-main`), falling back to the viewport corner where anchors are
unavailable, and uses the full-width phone placement below 672px (HS2-ZESCM2). The phone placement opens
8px below the project strip at the main column's top, also when a narrow toolbar wraps onto more rows,
so the Project select and the strip's other actions stay tappable while a request waits; it spans the
viewport with 8px insets, lies over an expanded terminal drawer, and scrolls within the viewport when
short (HS2-5FNTY7). Above 672px it opens 8px below the top of the main column's work area
(`anchor-name: --app-shell-work-area`), so the project strip, any state banner and the page header's
title and New ticket… action stay visible and reachable at every desktop width; it keeps 16px from
the column's right edge and scrolls once it would come within 8px of the viewport's bottom. Without
anchors it assumes the tallest desktop arrangement (Workbench header, strip and page header row)
(HS2-P2TP1P). While Settings →
Permissions shows, the shell does not float the popup over the form; the category lays the same
popup out in flow above its Automatic Decision and After Visible For controls, 24px apart, so a
pointer reaches those controls while a request waits and the countdown keeps running because the
popup stays visible. Opening a Permissions modal (remembered answers, the match editor, or the legacy
discard review), leaving the category, or opening a chat returns the popup to its usual host
(HS2-84XE8Q). The popup is a
`<dialog>`: while any other modal dialog is open (such as the Create ticket composer or a Web
Awesome drawer), which would leave a popover painted on top but inert, the watcher lifts it with
`showModal()` above that modal so its decision controls receive clicks, re-lifts it when a newer
modal opens, and returns it to a non-blocking popover once no other modal remains. While lifted it
takes focus itself (never a decision button) and blocks the dialog beneath until answered or
ignored (HS2-MAE27T). If a text field, select, or other editable control has focus inside the
modal, the watcher defers lifting a newly arrived permission request so the user can keep editing.
The request remains in Notifications. After editing focus leaves, the watcher waits 500 ms
before lifting the popup, so a click or move to another text field can finish. If another
editable field gains focus, the request keeps waiting until that field loses focus too; a newer modal
also stays above an existing permission popup while its form field is focused (HS2-HZK70N). A Web
Awesome modal that is still opening (between `wa-show` and `wa-after-show`) never has the popup
lifted over it: WebKit focuses the dialog's Close button first and moves focus to the autofocused
title a few frames later, so the watcher decides only once the modal's focus has settled, the same
in every engine (HS2-JT66F9).
Outside any modal the popup never takes focus: it opens as a popover while briefly `inert`, because
`showPopover()` on a `<dialog>` otherwise focuses its first button (Ignore) and would blur, and so
autosave, an inline editor such as ticket details (HS2-HZK70N).
Escape then belongs to the popup as the topmost surface: it acts as Ignore
(client-only, no decision) and never reaches the modal beneath, so the composer stays open
(HS2-S8K9BG). When a standalone AI conversation is open, the active permission request
uses a separate sidecar in that modal's interaction scope: the bottom sheet's companion card
(HS2-AP142N). At every width the conversation stays centered: the card docks above it, as wide
as the conversation with an 8px gap, and the conversation's height gives up the card's height,
so the permission's command, remembered-answer name, and decisions stay visible (HS2-YP9WXV).
When the request resolves, the conversation takes the room back. A press in the gap dismisses
the conversation; a press inside the card does not. A longer request scrolls within the card.
Neither surface covers the other's controls, and resolving the request uses the same
authoritative permission path. Ignoring its popup leaves an unresolved, answerable card in
the sidecar until the request is decided (HS2-VBG6W5). Standalone conversation dialogs use native light-dismiss and Escape behavior and
do not duplicate that dismissal with a header close button. The Notifications view, its
Pending/24 Hours/7 Days counts, and newest-first machine-local client history are scoped to
the selected project and switch immediately with its tab. When resolutions share a
millisecond timestamp, the most recently recorded one appears first (HS2-ERC966). A request that
disappears without this client resolving it is labeled “Decision made outside Hot
Sheet.” Responded history cards name the tool even when their action is empty, so a
response still identifies the permission it covered. They retain the full bottom inset
without a details box or decision-button footer, keeping the summary away from the card
edge. The right inspector region remains present and manually collapsible in this
view rather than changing the workspace width.

Server attention notices join the selected project's Notifications views and bell count
(HS2-ZP869N). Assignment and review notices are filtered by linked ticket store and the
checkout user's identity; terminal OSC 9 messages use the terminal's store. Open projects
follow the checkout-bound host notification topic when the server advertises it, including when
the document is hidden. Older peers retain the change stream fallback (HS2-5K3XFW). Event replay,
reconnect and reset refresh the HTTP inbox without a request timer. New notices show a toast while this window is active and use the desktop OS notification
plugin while it is in the background. Mark as read removes a notice from Pending but retains it
in the 24-hour and seven-day history. The view and badges update after acknowledgement from
another client. Phone layouts retain the same notice and action controls, and the local pause
switch suppresses interruptive presentation while keeping notices in the inbox. Off-server and
iOS push delivery is tracked separately in HS2-ZP869N's follow-up.

**Pause notifications** (HS2-QYA9SC) is an app-wide, per-device switch that stops permission
popups and halted-session prompts in every open project. It lives in popup actions and in the
Notifications sidebar footer, which offers Resume while paused. While paused, a "Notifications
paused" status banner in the shell shows how many requests are waiting and resumes with one
click. Requests still collect in Notifications and on project-tab badges, and an auto-Allow or
auto-Deny countdown freezes because its popup is not presented. 0-second auto-Allow keeps
running because it never interrupts. The pause is stored as `hotsheet.notifications-paused` in
localStorage, survives a reload, and other windows follow it through the `storage` event.
Toasts that confirm the user's own actions are unaffected. Server `/notifications` presentation
honors the same pause; pending notices remain visible in the inbox.

Ignore is client-only and hides the popup without answering. When the server advertises
durable Always Allow support, decisions span the popup in a red-outlined Deny slot and a
group of Allow for This Chat, Always Allow, and primary Allow Once choices. Without durable
support the final choice is simply Allow. Ignore sits at the bottom left, Pause Notifications
at the bottom right, and the auto-decision countdown with its stop control at the bottom
center. At phone width the decisions stack while every action stays reachable (HS2-WEMN20).
Per-project settings in the gitignored `.hotsheet2/settings.local.json` can turn
on auto-Allow or auto-Deny after 5 or 15 seconds or 1/2/5/15/60 minutes
(HS2-0XF17D, HS2-QAGSJK). The setting key is `permissions.automation`, with an
`action` of `off`, `allow`, or `deny` and a `delayMs` from the supported list. The
headless equivalent is `hotsheet-cli settings set permissions.automation
'{"action":"allow","delayMs":5000}' --scope local` from the project. Existing
browser choices migrate once, only when the local setting is absent and the
server accepts the write; the browser record is then removed. A failed read or
invalid value leaves automation Off. Clearing browser site data no longer erases
the project-local choice. The default remains 1 minute. Auto-Allow alone also
offers **0 seconds** (HS2-EBGCGW): each arriving request (and every presented pending request
when the setting is chosen) is allowed once before anything renders, so its popup never
appears, while the decision still goes through the same server route and is recorded in
Notifications history as "Automatically allowed". Ignored requests and requests whose
automation was stopped wait for a manual decision; a failed immediate send falls back to the
popup with its error and is never retried automatically. Auto-Deny deliberately has no
0-second option, and a stored or switched-to Auto-Deny with 0 seconds uses 15 seconds. The
timer accumulates
only while that request's popup is visibly presented, updates once per second, pauses when
hidden or ignored, and appears as flat text aligned with the decision buttons plus an
icon-only pause control whose accessible label and tooltip name the automatic outcome.
Stopping automation completely removes both the countdown and pause control for that
request while leaving it open for a manual decision. Timer ticks update only that text
node—not the application root—so an unrelated open Web Awesome select or popup retains
its live element, open state, focus, and selection. Automatic decisions use the same
authenticated route as clicks and are distinguished in client history.
If an auto-Allow countdown expires while the person is reviewing an Always rule, the
client sends Allow Once immediately and keeps that review open with an allowed status.
The next pending permission waits behind it until the person saves the durable rule or
chooses Skip Rule. A failed rule save keeps the review and its choices for retry.

The long tail of HS1 UI (rule-oriented query builders, saved-view management, stats, Announcer, telemetry
dashboards, print) remains **deferred**, each its own ticket after the floor lands. The
user-facing **Workspace grid** (internally `TerminalDashboard`) is active work:
HS2-946EQG settled its interaction contract from the
updated project/drawer wireframes. HS2-2ZCN7K shipped the global dashboard shell,
flow layout, magnification/hiding, and independent persisted width/high zoom
controls. HS2-ZTYJKD completes that visibility action: the eye opens a shared-component
Manage Workspace Visibility dialog, its badge counts terminals and AI chats hidden by the active group, and the
adjacent Select switches among device-local named groups. Default is permanent; named groups
can be created, renamed, and removed, and each group records workspace-item inclusion without
destroying sessions. The compact selector's open menu sizes to its option content instead of
the narrow closed control, so checkmarks and complete group names remain visible.
The eye and selector align with the Workspace grid toolbar's trailing inset, even when
their nested toolbar reserves room for a longer visibility-group name.
The grid's floating controls place a full-screen button immediately before the zoom pair.
Full-screen mode removes the operations and ticket rails and the main toolbar while
retaining project tabs; its button switches to Exit full screen, and selecting a project
tab restores the normal shell (HS2-6P63KW).
Production imports the canonical `@kerfjs/ui/select/register` boundary at boot.
The contract for that shared lifecycle keeps the latest open/close request authoritative
across interrupted animations and viewport changes; a previous close cannot hide a
reopened menu or return its geometry to the origin. Kerf beta.49 retains the lifecycle
installer shipped in beta.34's immutable npm artifact, and the production regression
exercises repeated interrupted close, resize, and reopen sequences at wide and narrow
widths. Consumers do not add popup delays or positioning repairs. The dialog's
tab toolbar remains transparent against the white dialog
surface rather than introducing a separate gray band. Visibility groups apply only to the
global dashboard; the project drawer
always shows its project's terminals and has no visibility controls. Newly created terminals
and newly created AI chats appear in Default and start hidden in existing named groups.
The dialog lists terminal and chat tiles beneath three inline toggle buttons: Terminals,
AI Shells, and AI Chats (HS2-1HAFAE). Turning a type off hides every item of that type
from the active workspace's list and dashboard, without closing the sessions. Each
visibility group persists its own type choices; older saved groups begin with all three
visible. Hide Listed / Show Listed apply only to rows of the enabled types in the active
group. No enabled types yields an explicit empty result and disabled bulk actions. Web
Browsers has no control until browser tiles ship under HS2-7VS6SF. AI Chats follows the
`ai-chat` feature area (HS2-4TKASN): while the feature is off the dialog offers only
Terminals and AI Shells, and the two share the row. Under the feature-area convention
(HS2-3GJZGG: no entry points, data kept, open chats stay), the segment remains while the
listed scope still has an open chat, so that chat stays controllable. An unavailable type is
never pressed or applied to the grid; when a workspace's stored choice held only AI Chats,
Terminals stands in until the person changes the selection, and the stored chat choice
returns with the segment. Each project heading carries a show-all or hide-all action
(HS2-HC67SP) that acts on that project's listed rows only. If any listed row is hidden, it
shows them all; if all are visible, it hides them all. The project name itself is the
control (HS2-DZH5GH): Kerf `ListHeader`'s title-action mode puts one native button inside
the heading, named "Show All <project> <types>" or "Hide All …" (the noun is the single
listed type, else Items). It is the header's only keyboard stop, with no trailing icon
button and no disclosure state. Hide Listed and Show Listed stay in the footer. A **Show minimized** checkbox in the dialog footer
(HS2-W1XEH7) is off by default and remembered per workspace. Off, items of minimized
project tabs are left out: they are not listed, not shown in that workspace's grid, and not
counted by the eye badge. On, they are listed and follow their own visibility: the open
projects' sections come first in tab order, then a **Minimized Projects** `ListHeader`
(divider before it, with a count) and the minimized projects' sections in tab order, their
headings one level below it (HS2-VYN8Q0). The heading is not collapsible because Show minimized
is already the opt-in; the grouping is the same `partitionMinimizedProjects` the grid sidebar and
rail switcher use (HS2-RNW1YT, HS2-2609BW). Hide Listed,
Show Listed and the heading toggles act only on listed items. The choice is stored as
`showMinimized` on the workspace's group in `localStorage hotsheet.terminals.visibility-groups`
(absent means off, so older saved groups read as off), and survives reload. Terminal kind comes from the creation request:
`connect` marks AI, ordinary/default-shell launches remain shell, and the kind persists
through PTY reattachment and broker-backed server restart. Legacy sessions without kind
remain shell; titles, command output, and OSC8 hyperlinks never determine kind (HS2-SE3RVM).
The dashboard always uses one
ungrouped flow, so there is no redundant project/none grouping selector. Terminal and AI-chat
cards share that flow in both the cross-project Workspace grid and the drawer's **Project
grid**. AI cards show provider, working/ready state, and the latest conversation summary.
Their preview bodies use a fixed natural canvas and the terminal card's one-pass uniform
scale, so increasing either grid's fit count shrinks the complete chat presentation instead of
clipping normal-size typography inside a narrow tile. The shared footer remains ordinary card
chrome, matching terminal cards. AI cards
retain their mixed terminal/chat drawer order, and reopen the owning project and embedded
conversation by click or keyboard. The global Workspace grid launcher uses the Lucide
`grid-3x3` icon, while the fixed Project grid tab in the bottom drawer keeps the distinct
Lucide `layout-grid` icon. The broader name leaves room for browser and other workspace
surfaces later.
The dashboard keeps a resizable left operations sidebar open by default. It presents one
`ListHeader` and the shared seven-day `ProjectSummary` for every open project. With multiple
projects, a leading `All projects` group sums each aligned trend day plus the completed-today
and in-progress counts. Every chart in that cross-project list uses the maximum of the summed
`All projects` trend as its shared scale, so equal bar heights mean equal activity across the
aggregate and each project; a single-project summary continues to use its own maximum. An inset
divider below that aggregate keeps it distinct from the individual project list. Each constituent
chart also draws the aligned aggregate values as slightly wider neutral-gray bars behind its blue
project values, so the total scale remains visible in-place; the aggregate row and single-project
case do not add that comparison layer. Every bar is scaled proportionally to that shared maximum
(a bar is `value / maximum` of the chart height, with only a tiny floor to keep a non-zero bar
visible), so a project's blue fill never exceeds its gray aggregate bar and a small day's fill
stays proportional instead of clamping up to a fixed minimum that would read as the whole day
(HS2-C9JM65). The project summaries open project statistics and the aggregate opens
cross-project statistics. The same bounded ticket-page response carries an exact seven-day
completion summary using browser-local calendar boundaries, so archived completions and rows
beyond the retained page remain represented without another request or polling. It remains usable beside
the grid and ticket rail at the supported 1024×600 floor, and can be hidden and restored from
the leading edge of the dashboard toolbar.
The dashboard keeps a resizable right ticket rail open by default and allows it to be hidden
and restored from the dashboard toolbar. That rail reuses the selected project's list and
notification views, compact workspace actions, content-sized project selector, and quick-ticket
launcher; board and settings modes are deliberately absent. The project selector is a Kerf
`PopupMenu` whose rows are checked choices (HS2-2609BW): it lists the open, non-minimized projects
directly and, only while any project is minimized, ends with a **Minimized Projects** item whose
submenu lists them with the Restore Project row presentation (tab name, folder or cloud icon, and
trailing status). Choosing a minimized project there switches the rail to it without restoring its
tab, as the selector always did; the Restore Project menu remains the way to restore a tab. Its view heading ends with the same
quiet separator used at the top of ticket collections, clearly dividing the white header from the
lowered scrolling ticket surface. The ticket collection keeps its intrinsic height inside that
surface so the rail remains the vertical scroll owner and every row stays reachable even when the
collection exceeds the viewport (HS2-8J0378). The launcher retains the shared blue pill presentation used by
list and column views but shortens its rail label to `Ticket…` so it stays on one line. The
rectangular list/notification
segmented control owns its full first row, while sort, selection actions, and the compact search
launcher share the second row. The rail's selected-ticket More Actions button opens the same context
menu as the project workspace, including Copy ticket ID for a read-only source (HS2-F0XZAX).
Activating search animates it onto a dedicated full-width third row, where tag-autocomplete
options stretch across the popup with consistently left-aligned labels. The rail uses 8px within
its project/header/content groups, a 4px top inset for the
connected control cluster, and an 8px search-row transition offset; its toolbar, selector,
button, and transition dimensions remain explicit geometry (HS2-4Y6SM9). This is the same
advanced search surface and state as the main workspace, including chips,
tag completion, attachment/presence filters, relative or local dates, and syntax help: the
rail, the workspace header, and the saved-view dialog's query field (as the form-field
variant `TicketSearchFormField`, aligned with the View name input, HS2-E40KC0) all render the one
shared `TicketSearchField` module over a Kerf-managed `SearchFieldModel` (HS2-5JXBQY), so
tag completion (Kerf's anchored suggestion popover), the date helper, and syntax help are
available wherever tickets are searched (HS2-N5G6JS). Every syntax-help example, including the
combined-filter example, is an activatable Kerf action `Chip` (a native button, so pointer,
Enter, and Space all work). Choosing one appends that example to the field's search and lets the
model commit it, so a filter becomes a chip beside the existing tokens. The help then closes and
focus returns to the field (HS2-FR1Y70). The labels read like the token chips they insert and
truncate rather than overflow at phone width; each chip's accessible name carries the whole
example ("Add is:up-next to the search"). A
well-formed structured value becomes a chip only after an explicit impossible continuation
such as trailing whitespace or Enter; incidental focus loss never commits a partial value.
Whitespace used only to commit a trailing chip is consumed with the token, so the caret is
immediately adjacent and one Backspace removes that chip instead of an invisible separator.
Quoted filters also remain editable until the closing quote and explicit commit delimiter.
Committed chips stay at their exact positions inside the editable expression, with caret stops
before, between, and after them; pressing Right Arrow from Chromium's before-chip, element-boundary,
or chip-descendant selection shapes reaches the trailing editable suffix instead of trapping the caret.
Queries such as `NOT tag:client AND parser` retain readable
boolean order. Compact 1.25rem chips do not make an otherwise single-line field taller or
misalign its icons. Ordinary text wraps at character boundaries while each chip wraps atomically;
the toolbar grows downward without clipping or moving peer controls. A chip can return to
editable text through its labeled edit action or a double-click, while removal leaves the search
focused at its former position. The expanded
search field keeps its single-line 1.5428125rem corner radius as content wraps onto additional
lines, instead of changing to a different radius. A paste into any Kerf search field (workspace
search, the saved-view query, guidance search, and terminal search) inserts the clipboard's
plain text only, with line breaks folded to spaces, at the caret and at the field's own type
size. The paste replaces a selection in either direction and leaves the caret after the inserted
text. Kerf’s SearchField keeps the paste in its own native Undo step (KF-BACCQE, KF-TBH48Z,
KF-F8GY3Z). Hot Sheet uses that public wiring in HS2-KM14VB. Both workspace and global ticket
search also accept case-insensitive
`AND`, `OR`, and `NOT`, with parentheses and the conventional `NOT` → `AND` → `OR`
precedence. `is:` predicates cover Up Next, an unexpired active claim, open (`not_started` or
`started`), closed (`completed`, `verified`, or `archive`, or any recorded close outcome, so a
Backlog ticket closed as not planned or obsolete counts; HS2-C7917F), structured duplicate close reasons,
`is:blocked` (a non-empty blocked reason, the same rule claim-next uses; HS2-2GCMY1),
and each named lifecycle state (including `backlogged`/`backlog` and `archived`). Every
supported `is:` value becomes a search chip; the chip tokenizer, the evaluator, the advanced-expression
check, and the syntax help derive from one list (`SEARCH_LIFECYCLES` in `inline-search.ts`), which a
parity test pins to the server's saved-view `LIFECYCLES` (HS2-2GCMY1). Expressions
are evaluated against the complete checkout rather than only the currently visible queue, so
an explicit archived or backlogged predicate can find those rows. Queue, Backlog, and Archive
switch from a content-sized view selector in the page
heading without a redundant separator above it. Selecting one ticket pushes the shared inspector
onto the rail's NavStack (HS2-FY06N4): the detail's single toolbar row holds Kerf's back control,
the ticket number, the ticket actions, and the rail toggle, its title, notices, and section tabs
stay pinned, and Back pops to the stable list with Kerf's push/pop animation. An uncached ticket pushes
at once with the inspector's row-backed partial detail while its full detail loads, and the loaded
detail replaces it in the same NavStack view without a second push (HS2-1ABEYX). Terminal sessions
and the dashboard grid remain mounted throughout rail navigation, visibility changes, and project
switching.
Every dashboard tile presents a read-only terminal card, while only visible and near-visible
cards progressively mount xterm runtimes in bounded batches. Offscreen cards keep their
lightweight text placeholder until intersection observation reaches them. Entering the dashboard
therefore paints the complete card layout before terminal initialization, and leaving it queues
detached runtime disposal in bounded post-paint batches rather than blocking project navigation.
This progressive boundary supports dozens of sessions without creating dozens of xterms or
WebSockets at once; dedicated and magnified interactive terminals still mount immediately.
Entering or leaving the grid renders the app once and creates or disposes no xterm runtime
inside the click; every browser run pins this with 48 sessions. The warm 100 ms transition
ceiling (median of three after a warm-up round trip) is enforced by `npm run test:performance`
on one worker, not by the parallel suite (HS2-9PDWMK).
**Terminal appearance (HS2-QNSS9C).** Every terminal surface (drawer, dashboard tile, magnified
view, previews, and the phone key bar backing) follows the app's light/dark appearance automatically;
there is no per-terminal theme choice yet (generic terminal theming is deferred). The surface colors
come from the `--hs-terminal-background` / `--hs-terminal-foreground` tokens: the light terminal uses
the page surface and text tokens, and the dark terminal keeps the original black canvas. Each xterm
resolves those tokens into its theme, derives its cursor and selection colors from them, and uses a
light-tuned ANSI palette on the light surface (xterm's stock palette in dark). A mounted terminal
re-themes in place when the system preference or the app's explicit theme changes, without
remounting or losing scrollback.
Each mounted dashboard xterm uses an exact 80×24 character grid at a
stable 1280×768 natural geometry. The resulting 5:3 invariant belongs only to the PTY
viewport: the surrounding card adds the measured spacing-token inset and footer height outside
that viewport, without another outer border. One canonical font geometry is established when the 80×24 xterm
is constructed, then a single uniform physical scale fits it to the available preview without
changing rows, columns, or glyph proportions. The terminal font stack is `ui-monospace,
SFMono-Regular, Menlo, "Cascadia Mono", monospace`. Windows' generic `monospace` is Consolas,
whose narrower cells made the 80×24 grid 1.47:1 and left part of every 5:3 frame empty; Cascadia
Mono, the Windows Terminal default, has the proportions the 5:3 geometry assumes (HS2-4PBGKF). At phone
viewport widths of 600px or less, the Workspace Grid defaults to one card across so the scaled
80×24 preview fills the available width. Its one-to-three-card zoom preference persists
separately from the desktop across and short-layout high preferences. A live drawer
terminal shown in any Workspace Grid or drawer project grid tile also renders and claims 80×24,
scaled to its card, rather than shrinking the PTY to the tile's fitted cell count (HS2-7VV2KN,
HS2-JQCGQF).
Magnified interactive terminals first fit their font
metrics to the available modal frame while keeping the same 80×24 rows and columns. Magnifying a grid tile
keeps the 80×24 contract in its larger interactive frame. On desktop that card is the largest
box the overlay fits at the terminal's 5:3 frame plus its inset ring and footer, with no fixed
width cap, so the terminal and its text grow with the window instead of letterboxing in a tall
card; the phone card keeps its full-screen presentation (HS2-KR0C0B). While
that terminal is magnified, its matching grid card replaces the live preview with a solid
terminal-background placeholder. A live tile instance moves into the magnified card, scales there,
then returns to the grid on dismissal without reconnecting. When no live instance exists, the card
mounts its own viewer and the grid preview remounts on dismissal. This keeps exactly one local sizing
claimant for that terminal through the transition. Fixed grid previews and the magnified terminal
never paint their emulator before the
first geometry pass. Each starts with `data-geometry-ready="false"` (hidden), so a busy main thread
cannot expose an unfitted constructor-size frame. Once fitted, the magnified terminal re-applies any
focus that was requested while it was hidden. Dedicated drawer terminals stay paintable and
focusable from mount (HS2-MHPHZB).
Dedicated project-drawer terminals are likewise fitted to their actual interactive viewport
and reserve one physical containment row;
server size echoes cannot restore the edge row that would otherwise be clipped. Abrupt drawer
changes such as maximize explicitly publish a post-layout resize boundary on the next animation
frame, with a settled follow-up, instead of depending on an observer that can remain one resize
behind the container. Fixed-grid preview surfaces reveal after one physical-scale pass. The preview
and its inset frame use the terminal background token, so unused space
cannot expose an unrelated gray surface. The computed tile height derives the 5:3 preview
from the card width, then adds the tokenized frame/footer chrome, so repeated viewport changes
cannot push the terminal outside its card. Dashboard
previews never accept terminal input. Click opens and focuses a separate interactive viewport
centered over a full-browser dimming layer; click-away restores the grid. The interactive tile
and dedicated drawer terminal show an inset focus outline while focus is within either surface
(HS2-EZ86D2). The tile footer exposes
an external-open action, and both that action and a footer double-click open the terminal in
its project's maximized drawer. A grid-tile double-click does the same, while right-click
exposes shared Open/Hide menu items. A Lucide ellipsis in the shared grid/magnified card footer
opens that exact same menu from the keyboard or pointer. The project drawer's grid (including its
magnified tile) renders the same menu with **Open** only, because terminal visibility is scoped to
the workspace dashboard and the drawer never applies it; only the grid that shows the targeted tile
renders the menu (HS2-V2CCN6). The dedicated drawer consumer re-fits after both
the immediate and settled layout passes, avoiding clipped cells and cross-surface resize races.
While that magnified viewport is open it is always the top-most surface: the overlay is a manual
popover that the shared top-layer watcher (`clients/web/src/top-layer-overlay.ts`) opens as soon as
it renders, so the browser lifts it into the top layer above the Workbench's rails, the terminal
drawer's clip, and every stacking context — a `position: fixed` overlay inside the Workbench shell
was clipped to the drawer and painted under the side rails (HS2-Z9PQSC). Both side-region
separators are suppressed and the workspace suppresses its own focus presentation immediately, so
no transitioning focus outline paints over the modal; the tile's own More actions menu still opens
above it because its popup enters the top layer later. On the first replay payload for a
fixed 80×24 dashboard consumer, the client removes only zsh's exact reverse-video partial-line
`%` marker when it leads the bounded replay. Ordinary percent signs, later output, and the
dedicated drawer stream are preserved unchanged.
When an attach WebSocket reconnects, the first server replay is authoritative: the client sends
the reset and replacement bytes through xterm in one parser write instead of clearing the visible
emulator while the replay is still in flight or appending the same bounded transcript again. An
empty replay remains an explicit binary attach boundary. This prevents a blank flicker, repeated
recent output, and stale ANSI modes from the disconnected stream leaking into replayed text
(HS2-0V2DYR, HS2-BQR774).
On a mobile layout, keyboard focus in the active dedicated drawer terminal promotes that
terminal to a fixed, chrome-free focus surface with only an accessible Exit action. Its bounds
follow `VisualViewport` offset and size changes rather than the layout viewport, so Mobile Safari's
virtual keyboard shrinks and repositions the terminal instead of covering its bottom rows. The whole
viewport behind the focused terminal is blacked out with the terminal background, so the app never
shows in the gap around it — e.g. below the terminal and above the iOS keyboard (HS2-JQPRXV). Exit
restores focus to the selected drawer tab; a later terminal focus may re-enter. A new terminal's
initial auto-focus retries stop once that focus has landed, so tapping Exit right after opening a
terminal cannot be undone by a pending retry reclaiming focus (HS2-Y9VK3C). On a larger
device, a terminal created from the drawer's New drawer item menu deterministically takes input
focus: its retries treat focus still held by the creating menu or dropdown as yielding, and for a
bounded second after mount it reclaims focus a closing dropdown restores to its trigger. A real
field the user moved to keeps focus, and the user's first press or keystroke ends that window
(HS2-FB4DKM). Drawer hiding,
tab/project replacement, and crossing to desktop invalidate stale focus-mode ownership
(HS2-GMTQZM).
The browser regression follows the complete user path with a newly created terminal: enter
Nano, resize the drawer up and down, abruptly maximize, move to the dashboard grid, magnify
and dismiss, then double-click back into the drawer. Every boundary asserts the current
claimed/grid geometry and visible xterm-screen containment. It samples the post-paint frames
through maximize, the fixed-grid preview, and the fitted magnified surface, so a stale or malformed intermediate frame cannot
pass on a correct final state alone. Returning from the dashboard to an already-open drawer is
idempotent and settles geometry without replaying the drawer's show animation.
The UX catalog mounts the same xterm frontend over deterministic ANSI fixtures rather than
substituting a text placeholder. Its preview is constrained to a realistic grid-card width,
the magnified variant receives the remaining stage width; the preview demonstrates the canonical
80×24 grid while the magnified terminal scales the same grid into that available stage. Its initial terminal focus is one-shot: later
xterm paints, including cursor blinking, never steal focus from catalog controls or close an
open Web Awesome popup.
If a render moves or re-presents the same live magnified viewport, it keeps a focused xterm
input focused afterward. A deliberate move to another control still wins (HS2-PSV7BG).
HS2-PD4MZ9 replaced its snapshot-only panes with xterm-backed interactive
viewports over the existing terminal attach WebSocket. HS2-586BVQ ships the project-only
bottom drawer over that same viewport boundary.

**Prepare Terminal Text… (HS2-HT9ESB).** Use the selected live drawer terminal’s
toolbar control or, on a phone, the focus toolbar and More Terminal Keys row.
With search expanded in a compact drawer rail, close search to use Prepare
Terminal Text.
The editor sends its full text as one paste to the terminal that opened it,
using the same newline and bracketed-paste behavior as clipboard paste. A
saved draft belongs to the terminal and checkout in the current browser tab.
It reopens after closing the editor or reloading the tab. Discard clears the
draft. A close request with modified text keeps the editor open for a choice.
If the opening terminal is unavailable, the editor keeps the text for another
attempt or for Save Draft.

When a launch restores remembered projects, the client holds a single project-restoration
surface until the remembered active project is registered and its tickets, workspace session, and
visible terminal resources have settled, then reveals it in one render boundary. The active board
never appears partially restored. Other remembered projects keep opening behind it and their tabs
appear in remembered positions as they register, so one slow or unreachable project no longer
delays the launch (HS2-X74D4B, which replaced the earlier reveal-every-tab-at-once rule). When the
remembered active root fails its first open, or there is none, the client waits for every project
and the one bounded retry, then restores the remembered active healthy or failed tab as before.

The terminal service is host-wide, while drawers are project-specific. The client assigns
each terminal to the most-specific open project root containing its immutable launch
directory before it builds drawer tabs or the workspace grid (HS2-S46J0W). A shell may
change directory, including into another checkout, without moving or closing its tab. A terminal
therefore appears once in the global grid and only in its owning project's drawer, including when several open
projects share the same server process. The service also reports the shell's current
directory from OSC 7 for display and checkout hosting. When the launch directory belongs to
no open project, the client uses the reported directory; older servers lacking a separate
launch directory use that same fallback. Only a terminal that reports neither directory goes to
the lone open project, so a terminal in another project's folder never lands in the first project
restored while the rest are still opening (HS2-XJ0KD6).

The project terminal drawer occupies only the center AppShell column, leaving the project
sidebar and ticket inspector at full height. It belongs to ticket views only: the
Notifications and Settings views hide the drawer entirely — neither the drawer nor its
"Show terminal drawer" restore affordance appears while either is open — and the user's
open/closed drawer preference is preserved so it returns unchanged on the next ticket view
(HS2-EQEJC7). Kerf's `fade-slide` collapse snaps the drawer track in one reflow while moving
and fading its fixed-size content on the compositor. Its 40 px restore action uses the
region's safe-area-aware bottom-end placement (HS2-4Y6SM9). Its compact rail switches between the decorated
grid, one undecorated interactive xterm session, or one embedded AI conversation that fills
the content area. The drawer renders only the selected dedicated session. On a tab switch,
the viewport controller parks the previous live xterm outside the page and restores it on
return while it remains in the bounded warm cache. The emulator keeps its scrollback and resumes
I/O from the last applied output position. The restored session claims its fitted size once
its geometry settles (HS2-3Z0TNH, HS2-V93PYF, HS2-9B8QHF). While a terminal tab is
selected, the rail's borderless end group shows **Clear Terminal** (Lucide `eraser`) before the
hide action (pressing it leaves keyboard focus in the terminal), and physical Command-K clears the focused terminal, like Command-K in macOS Terminal
(HS2-N2AG8V). Inside a terminal, Command-K clears instead of opening search; Control-K still
reaches the shell. Clearing is a view action: every mounted viewport of that terminal in this
client (dedicated, grid preview, parked) drops its scrollback and screen at once but keeps the
cursor line, and nothing is sent to the shell. The clear is then shared through
`POST /terminals/{id}/clear` (HS2-HA0Z3A): the server's replay keeps only the cursor's line and
starts a new output stream, so a reload, another client, or a remounted or reconnecting warm
viewport no longer replays the cleared output, and every attached viewport in any client receives
a replacement with that line. On Windows the clear also moves the cursor's line to the top of
ConPTY's own screen buffer, so a later resize repaint does not bring the cleared output back
(HS2-G1YTWQ); input typed meanwhile waits until that has happened, so its answer is kept. When the server cannot share it (an older server, or a detached
broker that predates the op and answers `501`), the local clear still stands. Beside them, a
borderless Kerf search icon (collapsible `SearchField` in its own toolbar group) expands into a
field when activated and searches the selected terminal with xterm's search addon (HS2-TWZSZF):
typing selects the next match incrementally and scrolls it into view, Enter and Shift-Enter step
to the next and previous match, an emptied field clears the selection, and Escape or blur on an
empty field collapses it back to the icon. Every match is highlighted and the active one more
strongly (HS2-M5QPED), in the `--hs-terminal-search-match` and `--hs-terminal-search-active-match`
theme tokens (`light-dark()` pairs resolved to the `#rrggbb` form xterm decorations need, and
repainted when the color scheme changes). While matches are highlighted, xterm's
`minimumContrastRatio` is 4.5 so text stays legible on them. xterm's DOM renderer (the one
Chromium and WebKit use) checks inverse-video default-color text, such as nano's bars, against the
wrong color and never adjusts it, so while matches are highlighted the viewport adds a scoped style
that gives such text on a match, active-match or selection background the theme background adjusted
to the same 4.5:1 (half for dim text), removed with the highlights (HS2-1930X3; upstream report
`HS2-8EVWBP`, WebGL renderer check `HS2-A2K5EC`). A borderless text control in its own Kerf `ToolbarControlGroup` after the open field shows the count (clicking it steps to the next match, Shift-click to the previous one, and keeps typing in the field; it is disabled with no matches):
"3 of 12", "No matches", or "1000+ matches" past the addon's 1000-match highlight limit. The count
follows query edits and re-counts when output arrives while the search is open. The active match
survives a drawer or window resize (HS2-SWY5DQ). When the terminal reflows, xterm drops or strands the
selection that the search addon steps from, and the addon refreshes its match list only after a delay.
The viewport therefore remembers the active match's index. After a resize it re-highlights and
re-selects that match through the addon's public API. If the match was on screen before the resize
and the reflow left it off screen, the viewport centers it; otherwise it keeps the scroll position the
reflow left, so a reader who scrolled away from the match stays where they were (HS2-X96PS0). It does this
before the next Enter or Shift-Enter step, and again whenever the addon's own re-search reports a
different match, until a re-search confirms it. If a redraw at the new width changes how many matches
exist, the same index stays active while it still exists. Emptying the field
(typing or Clear) or closing it removes the highlights and the count. Selecting another terminal
moves the search there and clears the terminal it left, including a terminal whose runtime loads
or is restored from the parked pool after the switch. Decorations are xterm's proposed API, so a
terminal turns on `allowProposedApi` at its first search; Hot Sheet calls no other proposed API.
The count sits beside the field rather than inside it because SearchField's trailing zone holds
only a compact control and the rail's end zone accepts only controls (Kerf gap `KF-8CDT8B`).
The open field's width is capped (Kerf's `--kui-search-field-expanded-width`: 15rem, 9rem on a rail
at or below 30rem); a longer query wraps inside the field. On a phone-width rail, and whenever a wider
rail's end would still push Hide past the drawer's edge, the count control leaves the rail so the
field, Clear, and Hide fit (HS2-HPDX81). The count stays available to screen readers as a visually
hidden polite status, and Enter and Shift-Enter still step through the matches. The count control
returns once the rail is wide enough again; `terminal-search-count-fit.ts` decides this from the
app-owned rail wrapper and Hide button, with width hysteresis.

**Phone search (HS2-7HPXCY).** On a phone (the mobile layout with a drawer at most 600px wide) the rail
holds no search field. Its borderless Search button opens the selected terminal full screen (focus
mode, HS2-JQPRXV) with a two-line search bar (`TerminalFocusSearch`) in place of the floating
controls, the Exit pill, and the key bar. The first line is a compact Kerf `Toolbar` whose stretched
center is a non-collapsible `SearchField` on the same model as the rail field, with Exit (the
minimize icon) at its end. Once the field has a query, a second compact `Toolbar` shows the count
(`ToolbarText`) with Previous Match and Next Match (chevron up and down, disabled with no matches) at
its end; the steps keep typing in the field. A visually hidden polite status announces the count
until Kerf's `SearchField resultText` (`KF-8CDT8B`) is installed. Exit leaves full screen, not the
search: a query keeps its highlights and active match in the drawer, the rail's Search shows pressed
and takes focus, and Search reopens the bar with the query. Exit with an empty field ends the search.
The tap-to-focus full screen also offers Search in its floating controls, which opens the bar there.
Tapping the terminal while the bar is open keeps it; another terminal starts without it. Widening to
the desktop layout ends full screen, and a search typed in the bar continues in the rail's field with
the focus. Tablets and desktops keep the rail field, where a long query can wrap. Kerf
keeps the end zone fitted to the field and the other controls as the query grows
(`KF-X9A8X9`). Whenever the drawer tab strip's fit changes (a resize, or the extra rail controls), the selected drawer tab is scrolled back into view through Kerf's `onFitChange` report. The strip scrolls freely without whole-tab snapping, so a clipped selected tab is scrolled only to its nearest edge and a wholly visible one stays put (HS2-R7ATJS, HS2-6CY096). A drawer tab wider than the whole strip (an AI chat at phone width, beside its model control, Save and Hide) keeps its natural width through Kerf's `TabBar allocation="content"`: the strip reveals the tab's start (icon and the start of its name) and the user pans through the rest, so the tab is never cut to a nameless sliver (HS2-RDF0YF, Kerf `KF-NC70QT`). Whether the rail yields room when the selected tab is short is open (HS2-H7XHE4). Its grid tab
never shrinks when terminal tabs consume the available width. The shared Kerf tab strip sizes to
its tabs until the rail is exhausted, then scrolls horizontally; its growing trailing slot keeps
the explicit quiet pill-shaped plus action immediately after the last tab and the drawer action
at the far edge. The terminal strip scrolls freely without whole-tab snapping (HS2-6CY096,
which retires HS2-3P7TZV's snap end room). A newly created selected tab is
revealed without stealing the dedicated xterm's one-shot input focus; plus
opens Kerf PopupMenu choices for Terminal (the default shell, renamed by HS2-92C6AR), AI shell, AI chat, and saved conversations.
The AI shell entry follows the installed providers (HS2-3HT4PA): with one it is named for that
provider ("Claude shell"); with several it opens a submenu of "Default (<provider>)" (the project
default, or this session's Drive choice), a divider, and every provider by name, each launching with
that provider's own default model and effort (HS2-EK24KF). At phone widths (480 px and narrower)
Kerf's PopupMenu places the submenu below its parent menu, or above when there is more room there,
never over it, so the AI shell row and its siblings stay readable (`KF-5PZ768`, HS2-282GTZ).
Default tab names follow what each terminal runs (HS2-HZK0NK): an AI shell is named after its
provider and numbered among that provider's terminals in the project ("Claude 1", "Claude 2",
"Codex 1", from the server-reported `tool`), and a plain shell is numbered among the project's
shells ("Terminal 1"). UUIDs and ULIDs share those numbered defaults (HS2-T9TE75).
Readable terminal ids keep their title-cased words, and a user's rename
always wins; renames are shared through the server (HS2-89FPV1, below).
The menu has no redundant heading, and only the AI shell submenu carries a disclosure chevron. Its popup keeps the commands within the
viewport as the drawer and window resize, and supplies native menu keyboard navigation
(HS2-ZKKRZS, HS2-R8SMK2). Kerf PopupMenu handles the rapid Escape and reopen sequence
(HS2-BH7NZ4, HS2-2E3DGQ). ArrowDown and ArrowUp move focus in the reopened menu, and
Enter selects the focused command (HS2-1PM38K).
The AI shell submenu reopens by hover and ArrowRight after any close, including an Escape close
followed by an immediate reopen and a breakpoint resize while it is open (HS2-GV7A43). Kerf's
PopupMenu owns that recovery since 5.0.0-beta.64 (`KF-A388BJ`), so the client carries no submenu
race workaround (HS2-ZKMCVW).
The rail and terminal inset
use Kerf's canonical 8 px within-group rhythm, and the tab-strip focus gutter and icon-label clusters
use 4 px (HS2-4Y6SM9). Option/Alt on either AI choice opens one in-app launch dialog
for a plugin-discovered provider, exact model identifier, and compatible effort (HS2-WMZ6Z5).
A plain AI chat click with no Drive provider choice lets the server pick (HS2-1D2JED): it starts
the project default, or the first backup in the saved order when the default is installed-but-limited,
names the tab from the provider that actually started ("Claude chat"), and shows one toast when a
backup started ("Started on Claude. Codex is at its usage limit until 3:40 PM.") or every provider
looked limited. The AI shell entry's Default row (or a lone provider that is also the default) does
the same for a new AI shell (HS2-3NE8RA); its tab is numbered under the provider that opened.
An Option-click choice, a named provider row, or a Drive provider choice is always sent as picked. See
[05-ai-tool-plugins.md](05-ai-tool-plugins.md) for the server walk.
**Drive and refused first turns (HS2-E0QB55).** Drive with no provider choice walks the saved order
past a limited default, using a backup's idle message-capable terminal, else its Drive chat ("Codex
Drive"), with the same toast. If a new default chat's (or new Drive chat's) first turn is refused at
a provider limit before any work, the same message goes to the next available provider. Its tab
replaces the original empty tab, and one toast says why. Otherwise the failure stays, with Continue.
No new controls; see [05-ai-tool-plugins.md](05-ai-tool-plugins.md).
**The Drive button names the provider the walk will use (HS2-99S0ME).** With no Drive provider
choice, the sidebar's Drive button (`DriveControl`) names the first step of that same walk, so
while the default reads Limited it reads "Drive with <backup>". Its tooltip, which is also the
button's accessible description, says why, in the toast's words: "Drive with Codex. Claude Code is
at its usage limit until 3:40 PM." The options menu's Destination names the backup's terminal or
Drive chat, and the running state follows the backup's Drive chat. When every provider reads
Limited, the button keeps the first provider and its tooltip says "Every AI tool looks limited;
Drive may stop at its limit." A Drive provider choice always names that provider, and the chat
button keeps the default's name. The client reads the sidebar project's launch availability once
while its Drive button has no provider choice, using the same reader as Continue below (re-read
only on `tool_capacity` events and stream resyncs, with one local timer at the earliest known
reset). Before the first reading, or if the read fails, the button names the default. The toast
still covers launch-time surprises the reading cannot predict.
**Continue with <next> (HS2-NAR3Y0).** A chat whose provider is at its limit keeps its Conversation
Unavailable banner (Kerf `StateBanner`) and gains one secondary pill action, "Continue with Claude
Code", naming the next available provider in the saved order. The halt popup (`HaltedSessionPopup`)
of a limit halt, or of that chat's failed turn, offers the same secondary action before its primary
**Open session**. Continue opens a new chat seeded with the transcript (or a new AI shell for a
terminal) and leaves the original as it is. A terminal's new shell receives the halted session's
transcript as context, read by the server from the tool's own session record (HS2-7NSYRN). One
toast says "Continued on <next> with the <tool> transcript." (naming only the latest turns when
earlier ones were left out). Otherwise it says the shell opened without the transcript, and why. It is never automatic, and the composer stays enabled,
so the original chat can always be retried. The client reads the project's launch availability
only while a chat shows a failure, a terminal shows a limit halt, or the sidebar's Drive button has
no provider choice (HS2-99S0ME, above), then only on `tool_capacity`
change events and stream resyncs. One local timer covers the earliest known reset. When the
provider reads Available again, the action hides, and so does a limit failure, along with its
chat-tab and halt-popup indicators.
Cancel, Escape, or closing aborts the whole launch without issuing a command; the former staged
prompts could accidentally launch with defaults after canceling a later prompt, and that
partial-cancel behavior is intentionally retired. Blank model and Provider Default effort use the
chosen provider defaults; effort choices contain only declared compatible levels and disable
for an unlisted or no-effort model; an unknown provider remains editable with inline validation. The dialog does not
change project defaults. AI shells use the real plugin-backed
`connect` launch path rather than treating the provider id as a shell command. A dedicated
xterm viewport receives focus as soon as it
mounts, allowing immediate typing without an extra click; this is a one-shot request that
does not make later refreshes steal focus. Opening the drawer also focuses its remembered
terminal or writable AI-chat composer, and explicitly activating any live drawer tab returns
focus to that surface, including an already-mounted terminal, unless the user moves focus
elsewhere before the deferred render settles. Project and terminal tabs share one pill-tab primitive, with
the close button before the label and optional leading/trailing state icons. Right-clicking
project, terminal, and AI-chat tabs offer Close Tab, Close Other Tabs, directional close,
and Close All Tabs. Drawer close ranges use the complete remembered mixed order, so each
action closes both terminal and AI-chat targets; terminal tabs additionally offer Rename.
The tab of a session an orchestrator started on this machine also offers Take Over from
Orchestrator and Take Over and Pause while the orchestrator owns it (HS2-6MNMVB,
[26](26-orchestration-projects.md) §26.16).
Human-readable defaults replace generated
ids. A rename is server state (HS2-89FPV1): `PUT /terminals/{id}/name` stores it in the
project's machine-local settings (`terminal.names`, `Scope::Local`), `GET /terminals` reports it
as the optional `name`, and a `terminal_renamed` change event (terminal id, new name) retitles
the tab live in every other client and device without a refetch. The name therefore survives a
reload, a project restore, and a server restart, and never renames the PTY identity; killing a
terminal forgets its name so a reused id starts fresh. A terminal can also disappear without
that kill (a restart without the broker, or a crashed broker replaced by a fresh one), so server
startup prunes saved names whose ids are not in the live terminal list (HS2-8A0FYR); an
unreachable broker, or one that does not list its terminals within 5 seconds (HS2-RSRATT),
skips the prune rather than wiping every name, and `GET /terminals` never
prunes. The browser keeps a rename locally only
while its write is in flight (or after a failed write, retried by the next terminal refresh),
and uploads renames saved locally before names moved to the server once, then drops them. A
terminal list read requested before a rename or reset settled cannot bring the old name back: the
settled write re-reads that project's terminals, and the newer read supersedes the older one
(HS2-FCNE7D). The
Rename dialog always opens on the current name of the terminal being renamed, never on a
previous rename's or an abandoned edit's text: each open is a new field session (HS2-MEW525). While a
rename applies, the dialog names the terminal's derived default in the field hint and offers
**Reset to default** (HS2-2Q7KTX): it retitles the tab to that default at once, drops any
browser-local copy, and clears the saved name with `PUT /terminals/{id}/name {"name": null}`,
whose `terminal_renamed` event (no name) returns every other client's tab to its own derived
default without a refetch. A terminal still on its default name shows no reset action. Each
terminal's name writes (rename, reset, and legacy uploads) run one at a time in user order; an
intent made while a write is in flight replaces any older queued one, so the last rename or reset
always reaches the server last, and the terminal counts as pending until its queue drains
(HS2-0E7Q6E).

A terminal whose AI session halted on an API error (HS2-HJ4D1H; see
[`05`](05-ai-tool-plugins.md)) carries `halt {error_type, message, agent, at}` in
`GET /terminals`, set by `POST /terminals/{id}/halt` and cleared by
`DELETE /terminals/{id}/halt`, normal successful completion, a new session start, session end,
or killing the terminal.
The terminal's **More actions** menu offers **Clear stopped state** while halted; this sends
`DELETE /terminals/{id}/halt?at=<episode-time>` so a stale menu action cannot clear a newer
failure. Each change emits a
`terminal_halted` event (with the message when set, without it when cleared), and the client
refetches its terminals on that event. A halted terminal's drawer tab replaces its busy dot
with a danger `triangle-alert` icon, and its dashboard tile replaces the state dot the same
way. Both name the error ("Stopped: …") in the icon's label and tooltip. Its project tab
shows the attention icon even beside notification and work counts. The icon's label and
tooltip name each waiting session (HS2-BM4Y6J): "<session> halted", "<session> is waiting for
your answer", or "N AI sessions need your attention: A, B" when several halted or questioning
sessions share the project. Clicking the icon selects the project and presents that project's
halted-session or question prompt again, even after it was dismissed or while notifications
are paused, so the waiting session stays reachable. The icon is dormant tab decoration, so the
keyboard route is the project tab's context menu (HS2-QEWM8K): while a session waits, its first
command is Show Waiting Session (the attention icon, described by the icon's label), which
presents the same prompt. The icon and its label clear as soon as the
halt clears or the question is answered, including in the terminal itself, and the menu then no
longer offers Show Waiting Session.
The phone project picker shows the same labelled danger icon for the selected
project and marks attention-bearing options with the icon (HS2-34VG07). The option names the
waiting session in the tab icon's own words, such as “Demo — Claude halted”, falling back to
“Needs attention” only for an unlabelled attention state (HS2-7G57F8). The selected icon names
the full reason. The phone route back to a dismissed prompt is the selected project's Project
Actions menu beside the picker: while a session waits, its first command is the same Show
Waiting Session the desktop tab menu offers. Selecting a project does not present its prompt
on its own.

**Halted-session prompts (HS2-E6KAWY, HS2-AFZ6SX).** An in-app top-layer card follows the
permission prompt layout: session and project identity, a danger status, the error detail,
quiet Dismiss and Pause notifications actions, and primary Open session. Open returns to the originating project and terminal or
driven chat; neither Open nor Dismiss clears the stopped indicators or server halt. Permission
requests take priority, including an ignored request still visible inside the foreground conversation. Modal form editing can
defer the prompt; acknowledgment occurs only when the browser actually presents it.

Terminal episodes use project id, terminal id, and `halt.at`; identical error type/message
reports preserve `at` and do not repeat the prompt. A cleared or changed halt starts a new
episode. Completed failed driven turns use the latest failed assistant message id and
`conversationError`; retryable errors and in-flight retries do not prompt. Unseen active episodes
wait during the app-wide pause; resolved sessions and closed projects leave the queue. Failed
terminal snapshot requests retain the last state rather than implying resolution. Initial,
reconnect, and overflow stream resyncs refresh only their project's terminal snapshot without
loading chrome; independent project responses merge and stale responses cannot overwrite newer
snapshots. Killing a halted terminal announces resolution to other clients. The pause
banner counts waiting halted sessions, and Resume presents them after pending permissions.

Claude Code `AskUserQuestion` in a Hot Sheet terminal appears as a waiting episode with a
top-layer notice and project attention marker (HS2-KP9K85, HS2-SWY32A). The notice renders
all questions, their choices and descriptions, multiple selections, and free-text answers.
Each question reads as a bold sentence above its Kerf `RadioGroup` or `CheckboxGroup` (or, without
options, its answer field) and names that group; no frame surrounds the choices, so a long question
never sits on a border (HS2-VYE8TW). It checks that each question is answered before sending the answer to the exact live episode.
“Answer in terminal” clears the shared notice, releases the hook to Claude's native question
prompt, and opens the originating terminal. A `terminal_question` change refreshes the snapshot; `PostToolUse`,
failure, session end, or terminal removal clears it. Repeated reports for one tool use keep
one episode, while a later question gets a new key. A stale notice cannot answer a newer
tool call or session.

Acknowledged episode keys persist in `hotsheet.halted-session-seen` and merge across windows.
Inactive history is capped at 256; active acknowledgments and those awaiting project snapshots
are retained. Unavailable storage preserves this window's dedupe, but cannot promise reload
dedupe. A new device with remote `last_error` and no corresponding local failed assistant id
retains the stopped indicator without a prompt; durable cross-device failure identity is
tracked by HS2-DQ5Q92, related to HS2-14X4AF. This prompt does not add OS notifications or a
server-notifications-center view.

Driven AI chats also retain provider failure text in their conversation alert and show the
same labelled danger icon in their drawer tab and dashboard tile (HS2-AZVE3P). Restored
connections expose their saved `last_error`; starting a retry clears stale feedback immediately,
and completion or interruption leaves no stopped marker. Transient provider retries do not
mark a chat halted. See [`13`](13-drive-transport-interface.md) for the wire contract.

A terminal whose AI session runs with Hot Sheet's hooks active (HS2-EV1XK3; see
[`05`](05-ai-tool-plugins.md)) carries `ai_connection {agent, at, source}` in `GET /terminals`. It is
set by `POST /terminals/{id}/ai-connection` from the session's `SessionStart` hook or by a
successful interactive permission hook's authenticated `/permissions/ask` request. The latter
updates the indicator while the answer is pending if `SessionStart` was missed (HS2-XYSXVT).
It is cleared by `DELETE` from `SessionEnd` or by killing the terminal. A session reported
while a command started from the terminal's shell held the foreground is also cleared when
the shell takes the foreground back, so a crash or a missed `SessionEnd` cannot leave the tab
connected (HS2-Z1W068). Each change emits a
`terminal_ai_connection` event. The client refetches its terminals on that event and on a
`permission_asked` event, so a visible prompt reconciles the indicator even if the separate
connection event was missed (HS2-XYSXVT). The session id and Codex `codex_home` the hook
reports stay server-internal; Codex halt detection and terminal usage use them to follow that
session's own rollout ([`05`](05-ai-tool-plugins.md) §5.7, HS2-FKM97G, HS2-CYHAWB).
`last_hook_report {agent, at, source}` records the latest trusted `SessionStart` or interactive
`PermissionRequest` report for that terminal. It remains after `SessionEnd`, but disappears on
terminal exit/kill or server restart. Each report emits `terminal_hook_report`, which also
refreshes the client. The drawer and dashboard connection labels show its time and source,
explain that MCP connectivity is separate, and point to the read-only
`hotsheet-cli hook-diagnose` bridge test. An old report never marks a session connected.

- **Connected:** the drawer tab and dashboard tile show a neutral Lucide `plug` icon ("Codex is connected to Hot
  Sheet: its permission prompts come to the app"). This applies to any terminal, including a
  plain shell where someone ran `codex` or `claude` by hand.
- **Primary session (HS2-YHQM67):** the project's primary AI session for proactive feedback
  delivery (`feedback_primary` from the server, HS2-DB2FQ2) shows two icons: its connection plug
  and a Lucide `heart` beside it (HS2-1WFGX1), on the drawer tab and the workspace tile alike, and
  its label adds "Primary session: feedback notifications for this project are sent here." Every
  other connected session shows only the plug, so a secondary session is never drawn as
  disconnected, and a session whose hooks never reported shows no heart. Closing the primary moves
  the heart to the promoted session.
- **Choosing the primary (HS2-H3S7YQ):** right-clicking an AI terminal's drawer tab offers
  **Receive Feedback Notifications** (Lucide `heart`, "Instead of the oldest AI session.") after
  Rename; the drawer grid's and workspace tile's More actions menus offer the same command. Choosing
  it moves the heart to that session on every connected client (the server's
  `terminal_feedback_primary` event triggers a terminal refetch; no polling). The chosen session's
  menus offer **Stop Receiving Feedback Notifications** (Lucide `heart-off`), which returns the role
  to the oldest session. The command is disabled, with its reason as the tooltip, for a shell
  terminal, an ended session, a session that cannot receive pushed messages, and the current
  derived primary. The choice lasts while the chosen terminal lives and is not kept across a server
  restart; see [05](05-ai-tool-plugins.md) "Human ticket feedback delivery".
- **Hooks without MCP:** a session whose hooks route permission prompts but whose `hotsheet-mcp`
  is not connected keeps the connected plug (and the heart when primary) in the warning tone, with
  the "MCP not connected" label (HS2-YHQM67 replaces the earlier `unplug` for this state).
- **Not connected:** an `ai` terminal that is still running without a report after a 15-second
  grace period shows a warning `unplug` icon. Its label explains that the session's permission
  prompts stay in the terminal and how to fix it: run `/hooks` in Codex, or run
  `hotsheet-cli setup --refresh` for other tools. The grace period is a local timer that only
  re-derives existing data; it sends no request.
- **Combined states:** the drawer icon sits beside its busy dot and the tile icon beside its
  activity dot; a halt outranks both projections (HS2-8WEY8X). Plain shells that never reported
  in show no connection icon. Project attention represents halted errors; connection warnings
  remain on the affected sessions, which can still use terminal-local permission prompts.

Project tabs reorder among projects; terminal and AI-chat tabs reorder together in
one mixed drawer strip by dragging across either kind. Both strips use Kerf's controlled
`TabBar`/`TabBarItem` composition and one `wireTabBars` delegation. Both use manual activation:
Left/Right/Home/End move focus without replacing the focused controlled tab node, and
Enter/Space explicitly selects the project or live drawer surface. Project order is stored with the
open-project roots and restored without changing the remembered active project. Each
project's mixed drawer order is stored device-locally and remains stable across refresh and
drawer reopen. Holding Option/Alt when opening the menu changes the directional action to the
left. Alt+Shift+Left/Right reorders the focused drawer tab without losing focus. Deferred
post-reorder focus restoration yields when the user has already focused a different control,
so a pointer reorder cannot steal the following keyboard shortcut. Closing a
selected terminal or chat chooses the nearest remaining tab to its right, then left, across
both kinds before falling back to the grid.
Closing a terminal is idempotent: if its process has stopped and the terminal host has
already reaped it, Close Tab still removes the stale client tab instead of surfacing a
not-found failure (HS2-DPTG65).
Closeable tabs reserve the same trailing state slot even when it is empty, balancing the
leading close control and preventing labels from shifting when status appears. Terminal tabs
use that shared tab surface directly rather than layering a second selected background inside
it. Every selected and unselected tab is reachable in sequential Tab order, while
Left/Right/Home/End traverse the current tablist and Delete/Backspace closes the focused
closeable tab. The segmented dashboard and view controls likewise expose each choice in Tab
order. The horizontally scrolling tab strips reserve a canonical 4 px inset on every edge so pill shadows
and focus rings remain complete at either end. The project strip places the dashboard-mode
buttons in `TabBar`'s leading slot and the add-project action in its trailing slot. The drawer
strip keeps its Project grid control fixed in `TabBar`'s leading slot, outside the scrolling
tablist, as a pressed toggle button while the grid view shows (Kerf beta.123 removed pinned
tabs, `KF-K6GKN3`, HS2-T8SPNP), and places create/hide actions in the trailing slot. A dedicated terminal uses a canonical 8 px inset and shares
one domain background token between its session container, viewport, and xterm theme, so
the edge area is symmetric and visually continuous with the terminal canvas.
Double-clicking the rail, Project grid control, or any terminal tab toggles drawer maximization while
preserving the last manual height. If the drawer was manually dragged to its maximum,
the next double-click restores the default height so the gesture visibly changes it
(HS2-S751KR). Closing the selected terminal follows HS1's
nearest-neighbor behavior (right first, then
left, then the grid). The rail deliberately omits global visibility/group controls and collapses
to one bottom-end Kerf floating toolbar containing the restore action. Its Kerf restore wrapper is
positioned against the center main column rather than the whole viewport, so an open inspector does
not displace the action into inspector content (HS2-3ZGWMN). The same Kerf floating-toolbar
composition owns the bottom-end zoom pair in both the global workspace grid and the drawer's Project
grid, while the application continues to own visibility, actions, and safe-area-adjusted positioning
(HS2-W3GPHW). Dedicated Chromium sessions use xterm's DOM renderer because
real PTY profiling found WebGL could delay incoming output under sustained load
(HS2-36P1NP). Apple WebKit also uses DOM for glyph compatibility. Firefox
retains WebGL, verified by a real local PTY profile (HS2-527G7P), and falls
back to DOM if it is unavailable. Sessions refit only
after a drawer resize gesture settles. While
the splitter is held, neither dedicated xterms nor grid-tile geometry is recomputed and no
intermediate PTY size claims are sent; this avoids the old debounce behavior that still fired
during a slow drag.
Their library-owned DOM is protected from application morphs, so committing a resize keeps
the same xterm instance and WebSocket instead of reconnecting the shell.
Global project/terminal jump actions open this drawer on the matching project and terminal.
Drawer visibility, height, selected terminal per project, and independent short-container
zoom are device-local. Switching projects applies the destination project identity and its
remembered drawer surface atomically, so a dedicated terminal never passes through a transient
project-grid render or emits an unintended 80×24 sizing claim. Terminal metadata refreshes do
not activate a grid; PTY resizing remains lazy and follows only the surface actually presented.
Drawer scale always uses the 1–3 short-container model. Level 1 makes
one 160px-minimum row fit the available drawer height and flows additional terminals
horizontally. Levels 2 and 3 instead mean columns across the available width (treating widths
below 240px as 240px), wrap left-to-right into additional rows, and scroll vertically. The
drawer and workspace grids measure the element that currently renders them: their size
observer re-binds after every render that replaces it (a Settings/Notifications round trip
remounts the drawer, as does a startup that restores it open) and ignores the 0×0 report of a
hidden or detached node, so tiles track the live drawer size through window and side-panel
resizes without a manual drawer drag or project switch (**HS2-0PF13V**). Its
accessible vertical splitter persists heights from 228px
through the live boundary immediately below `PageHeader`, so it can consume the full
ticket work area on taller windows instead of stopping at the former 520px cap. At the minimum,
continued shrink resists for a 48px overshoot; releasing within that range keeps the 228px
drawer, while persisting beyond it is treated as an intentional collapse. Grid zoom is not
shown for a dedicated full-size terminal.
The drawer rail keeps the New drawer item (+) action beside the last tab and the Hide terminal
drawer action at the rail's trailing edge (the TabBar's `end` slot; its wrapper fills the rail,
HS2-RGF5NE).
Closing a terminal tab shows at once (HS2-FGE5TH). A remote host can take seconds to end a
terminal, so each closing tab stays in place as a busy tab (Kerf `TabBarItem` `pending`, with a
trailing `LoadingSpinner`): it keeps its width, has no close button, and asking to close it again
sends nothing. The selection moves to its neighbor immediately. When the server confirms, the tab
leaves the drawer. If the server refuses, the tab returns to normal and shows the error.

Adding or removing a drawer item never passes through the Project grid (HS2-AQ40G7), because
the grid mounts every terminal as a tile, reparenting live instances and claiming each tile's PTY
size. A new terminal, AI shell, or AI chat appears at once as a selected pending tab (Kerf
`TabBarItem` `pending`, with a trailing `LoadingSpinner`), and the drawer content shows a busy
`EmptyState` ("Starting Claude…"). The pending tab is not closable, draggable, or remembered as
the drawer selection. When the server answers, the placeholder stays under the created id until
the refreshed snapshot carries the item, and then the live tab replaces it in place. If the
person selected another tab meanwhile, the new item does not take the selection. A create that
does not respond within 15 seconds is aborted, so the terminal-create queue continues and the
server-busy indication clears (HS2-S2T4VJ). Once a terminal is accepted, its tab waits up to 10
seconds for the authoritative dashboard state to include it; a change-stream update may complete
that wait without polling. A rejected or timed-out create keeps its tab with the project-specific
error and **Retry** and **Close** actions. Closing the failed tab returns to the prior selection;
when that tab or placeholder was closed while the create was pending, it selects the last open tab, or the Project grid
when none is left (HS2-YAME3D). Retry starts a new attempt. A terminal failure also shows a toast when its failed tab is out of view and keeps the drawer message,
while an AI chat failure keeps the app error. Closing a live selected tab selects its neighbor before the delete request, and returns
to the tab if the delete fails. Only closing the last tab shows the grid.
Double-clicking non-interactive space in the drawer rail toggles that measured maximum
and the last manually resized height (or 320px before the first resize); tab and action
buttons do not trigger the toggle. Maximizing is temporary and does not overwrite the
persisted restore height. Explicit hide/show changes animate the drawer's height and
content for 200ms (and honor reduced motion); manual pointer/keyboard resizing and rail
maximize/restore remain immediate. The terminal content stays mounted only through the
closing transition, then releases its viewport resources. Magnification remains a
temporary viewer over the same PTY.

## 6.7 Terminal display & multi-viewer PTY sizing

> **Status: the server arbiter and browser viewport are built (HS2-BD7Q74,
> HS2-PD4MZ9).** The cross-device
> generalization of HS1's terminal "borrow-stack" (docs/54), which worked locally but was
> never designed for remotes. `hotsheet-terminals::SizeArbiter` implements the model below —
> leased viewport claims, focus-follows (default) + smallest/largest/pinned, the
> `SIZE_FOCUS_HOLD`/`MIN_DELTA`/`RESIZE_MIN_INTERVAL` guards, and disconnect self-heal — wired
> into the WS attach (Text `{resize}` claims in, `{pty_size, driven_by, answered_by}` decisions
> out, plus the applied size right after each attach replay — HS2-7Y1BQ2, HS2-0GZZHV). The
> client consumes those decisions through the credential-hiding local bridge described
> below.
>
> A Windows server adds `pty_backend: "conpty"` to every decision (HS2-X4RZA7). ConPTY answers a
> resize by repainting its screen from the top row down, so the viewer then sets xterm's
> `windowsPty` option: when rows grow, xterm adds them at the bottom instead of pulling
> scrollback into the screen, and the repaint rewrites the rows the viewer already shows. Without
> it, the repaint overwrote the history lines a growing viewer had pulled down. A replay is
> parsed at the viewer's size, not at the size its history was printed at, so the viewer splits a
> replay before each in-band repaint (`CSI 8;rows;cols t`) and first feeds the rows above
> ConPTY's screen top into scrollback: it moves to its bottom row and writes one line feed per row
> its cursor sits below ConPTY's cursor row, which the repaint's closing cursor move names (or,
> when the repaint leaves the cursor hidden, the previous in-band size's last row). Live output
> waits until the split replay is parsed (HS2-8QY2ZX).

Each rendered pane owns a stable random viewer id and one WebSocket attachment to the
existing PTY; opening another pane or magnifying the terminal attaches another viewer and
never calls terminal creation. The browser URL is same-origin and secret-free. The Node
bridge performs the upgrade and applies the loopback server credential to the upstream
connection for a local terminal. The packaged macOS host mounts the same WebSocket
bridge as the Vite development server. Within Vite, the config graph's WebSocket
handler and the SSR graph's project-open HTTP handler share one process-scoped
session registry. A successful project open makes terminal upgrades immediately
attachable.

The dashboard's metadata refresh reads only the terminal list. It does not fetch and retain
a second full REST scrollback snapshot for every tile: each xterm's attach WebSocket is the
single source for live output and its initial replay. The PTY host captures that replay and
subscribes to future output under one lock, so output racing an attach cannot be duplicated or
lost. If a viewer falls behind, both direct-server and detached-broker paths send an explicit
`{"terminal_replay":"replace"}` control before the atomic replacement snapshot; the browser
submits the emulator reset and snapshot as one parser write, then continues from the paired fresh live receiver
(HS2-5W0V9M). The PTY host trims its byte-capped replay only at ANSI-ground and UTF-8 character
boundaries, so eviction cannot expose a control sequence's parameter tail as ordinary terminal
text (HS2-BQR774). Read-only grid previews keep no xterm
history, temporary magnified dashboard viewers keep a fifth of the configured history, and dedicated
interactive terminals retain the full configured history (5,000 lines before the limits load; see
§6.7.8, HS2-Y5DYC0). Disposing a viewport cancels its frames,
timers, observers, xterm subscriptions/addons, and socket; repeated magnify/dismiss cycles are
covered as a stable-resource lifecycle rather than allowing detached viewers to accumulate.

The viewport renders ANSI/VT output with xterm, forwards typed input as terminal text, and
sends `{viewer_id, cols, rows, focus, visible}` claims on connection, geometry/focus/
visibility changes, and a five-second lease heartbeat. The heartbeat renews server state;
it is not request polling. Scaled dashboard previews observe their untransformed viewport
frame for visibility, so CSS scaling cannot turn an onscreen terminal into a false hidden
sizing claim. Disconnects retry with bounded exponential backoff, while
dispose closes the socket so the server removes that viewer and self-heals its chosen size.
Client claims normalize transient non-finite geometry to bounded integer dimensions. The server
drops any JSON frame carrying a malformed `resize` member instead of forwarding that protocol
text to the PTY, so a hidden or transitioning viewport cannot echo control JSON into the shell.

Interactive magnified and dedicated terminals register an xterm link provider for the same
ticket-reference grammar used by rendered ticket details: current slugs, retained `HS-N`
legacy numbers, and explicit `@project-id/SLUG` references. Activation uses the owning
terminal project as the preference for an unqualified match, then opens the existing stacked
ticket reader or its not-found/ambiguity feedback. The provider reads xterm's parsed buffer
and ranges rather than terminal DOM or HTML, so ANSI styling, wrapped rows, WebGL rendering,
selection, focus, and normal input remain intact. Dragging to select text within a ticket
reference does not activate the link or reopen a dismissed reader; after clearing the
selection, ordinary clicks activate references again (HS2-H6ZXNM). Scaled dashboard previews deliberately do
not register the provider. Magnified desktop terminals fit their real xterm row/column grid to
the available frame, keeping glyph proportions, pointer hit-testing, selection, and visible cells
aligned with the input surface
(HS2-2DW829).

**Reused grid terminals (HS2-AMNNBR, HS2-TBQQ00).** Switching from a project's drawer grid
into the workspace grid, toggling the workspace grid's full screen, and returning to the project
grid all re-render the tiles' containers, but never recreate a mounted terminal. When a re-render
leaves a fresh viewport placeholder with the same project, terminal, and mount-time configuration
(display mode, mount and grid policies, presentation class, magnified card) as a live viewport it
removed in the same pass, the live element moves into the placeholder's place and is told to
re-observe its new frame (`hs-terminal-viewport-reparent`); its emulator, scrollback, and attach
socket survive, and only its scale is refitted. A workspace-grid refresh also keeps the last
snapshot's tiles on screen instead of swapping them for the loading state, which would otherwise
unmount every live tile. A placeholder with a different configuration (for example the magnified
view of a previewed terminal) still mounts its own viewer.

**Kept-alive drawer terminals (HS2-WGTQ6X, HS2-3Z0TNH).** When switching projects, hiding the
drawer, or selecting another tab leaves a dedicated terminal without a visible host, its
viewport (`data-mount-policy="keep-alive"`) is parked instead of disposed:
the live element and its xterm emulator move into a hidden holding area. Parking closes its
I/O socket and cancels reconnects. When the same terminal renders again, the parked element
replaces the fresh placeholder, so existing content appears on the first frame. A new attach
uses the emulator's last applied stream position to append output produced while hidden.
The existing replay protocol replaces the snapshot when the cursor is unavailable. If parking
interrupts a tail-first replay before the full snapshot arrived, the restored viewport requests
the full snapshot so the earlier history is still available.
When a tile, Magnified card, or dedicated session adopts the same viewport in a single render,
the visible terminal keeps its attachment through the handoff.

**One I/O socket per visible dashboard tile (HS2-3Z0TNH).** Workspace Grid and drawer
project-grid tiles follow the same rule as the drawer. That applies to a lightweight preview and
to a hosted dedicated instance alike. A mounted tile stays observed with the same 160px margin
that triggers its progressive mount. When the tile leaves the page (scrolled away inside its
grid, or in a hidden grid), its viewport detaches: the I/O socket, heartbeat and pending
reconnects stop, and its emulator and content stay. When the tile returns, the same emulator
reattaches once from its last applied stream position. A tile that is offscreen carries
`data-offscreen="true"` on its live viewport. The drawer or a Magnified card reclaims a detached
instance with its own resume, so it reattaches once. User activity never reattaches a read-only
preview (HS2-KRQRWH); only the owner's resume does. The maintainer chose this over a shared
low-rate snapshot socket and over a live socket for the focused tile only (2026-12-19).
Project activation parks the outgoing project's keep-alive viewports
before changing the selected project signal, so pending xterm rendering in
the old project cannot hold the destination's first frame during PTY output
(HS2-DM2SK3).

- **Sizing:** the socket closing releases the parked viewport's size claim. The restored viewport
  sends its settled dimensions after attach, and an actual input interaction can take sizing ownership.
- **Resources:** parking releases a Firefox WebGL context, since browsers cap live contexts
  per page. The first resumed frame paints with the DOM renderer, and Firefox restores
  WebGL on the next frame. Chromium and Apple WebKit already use DOM.
- **Bounds:** at most the configured warm-terminal limit (§6.7.8; 12 before the limits load)
  stay warm, and the oldest is evicted first. Lowering the limit evicts the extra parked
  terminals at once. Closing a project evicts its parked terminals.
- **Focus:** a restored terminal takes input focus only when a pending focus request names
  it. Closing a drawer tab from the keyboard keeps focus on the tab bar and cancels older
  deferred input-focus frames, so the newly selected tab keeps focus through repeated Delete
  presses (HS2-DAXSH5).

**One instance in the drawer and the grid (HS2-EYD24K, HS2-QV814W).** A visible grid tile can
mount a never-opened terminal as a full dedicated instance, with its normal scrollback, while
there is room under the warm-terminal limit. A terminal already opened in the drawer uses that
same instance in the drawer's project grid and in the Workspace Grid. The instance moves between
visible places by reparenting, which preserves both emulator and socket. If the instance was
parked before a tile shows it, it resumes its I/O from the last position. It sits inside the tile's
morph-skipped preview placeholder, so a re-render never clobbers it. Only visible and near-visible
tiles cold-mount, at the existing progressive pace of two per turn.
A grid creates such an instance inert and hidden. If its tile runtime is disposed and the same
element is later mounted interactively in the drawer, that mount clears the inert state, so
the terminal can always be focused and typed into (HS2-E2YQMF).
A tile is inert and always shows the end of the output. xterm 6.0.0 defers a renderer resize
while the moved instance is not yet visible, but syncs its scroll area only before that resize
lands. The tile then kept the previous grid's scroll height and sat a few lines above the bottom.
The runtime therefore re-syncs xterm's viewport after each render (a guarded internal call until
xterm does this itself), and a tile left above the bottom returns to it on the next frame. That
correction is tried at most three times per resize or presentation change (HS2-7JS89G).

The owner tells the instance where it is with `hs-terminal-viewport-presentation`. In a tile:

- **Size:** at every viewport width and every Workspace Grid or drawer project-grid zoom level,
  the instance renders the dashboard's 80×24 grid at the dashboard font and line height, like the
  lightweight preview, and claims 80×24. Zoom changes only how many cards fit, and so the card
  size the grid scales into, never the grid or the font. It never fits the tile's own cell count:
  a fitted claim shrank the shared PTY to about 47×12 for a desktop card, and every other viewer
  then showed that small grid (HS2-JQCGQF, HS2-JWKD3W).
- **Scale:** the 80×24 screen is uniformly scaled and centered in the card, so it fills the card
  along one axis. Before its first geometry pass, and while another viewer drives the PTY, the
  tile shows the reported PTY grid scaled and contained the same way.
- **Input and focus:** the instance is `inert`, input is disabled, and its scrollbar is hidden.
- **Sizing:** a visible tile claims 80×24 through the normal sizing arbiter. The claim is
  always passive, even for a tile mounted by the click that opened its grid: a tile is inert, and
  opening a grid is not opening that terminal, so the tile drops the mount gesture (HS2-JQCGQF).
  It takes effect only when this viewer is the last human-interacted one (a moved drawer instance
  keeps its viewer and therefore its authority; HS2-1YX5VS). Otherwise the tile mirrors the
  driver's size.
- **Resources:** it holds no WebGL context.

Returning to the drawer restores the drawer font, refits the instance, and claims the drawer's
fitted size. If the drawer and a tile both
ask for the instance in one pass, the drawer wins. A tile still on screen while the drawer shows the
terminal falls back to its lightweight preview. A tile that leaves the page parks the instance
again.

Tile-hosted and parked instances share the warm-terminal limit. Beyond it, new tiles use the
lightweight preview. Lowering the limit evicts the oldest warm instance and returns its tile to
the lightweight preview. When room becomes available, a visible overflow preview can promote to
a full instance. Tile presentation always uses the DOM renderer and has inert input; on a later
drawer visit, Firefox may restore WebGL. A magnified card adopts a tile-hosted or parked live
instance, refits it to the card, and returns it to the tile or parking on dismissal. It mounts a
separate interactive viewer only when no live instance is available. A just-active instance parked
during an intermediate render keeps its warm slot ahead of older tiles, so a phone drawer/grid
transition does not discard it before its destination appears (HS2-SA08XA).

Renderer choice follows real PTY measurements and browser compatibility.
Full-size dedicated drawer terminals use xterm's DOM renderer on Chromium
and Apple WebKit. Firefox keeps WebGL, with DOM fallback after load failure
or context loss. Renderer selection alone is not proof of painted glyphs.
The fixed 80×24 dashboard grid and magnified surfaces also use DOM.
Read-only previews are uniformly CSS-scaled, while interactive magnified
surfaces keep 80×24 and scale their glyphs to available space. Browser coverage
checks DOM rows, screen containment, and rendered output; Firefox's WebGL
parking and restore behavior has separate unit coverage.

Terminal viewers must initialize on ordinary LAN HTTP origins as well as HTTPS/localhost.
Viewer identities use native `crypto.randomUUID()` when exposed, otherwise a UUID built with
`crypto.getRandomValues()`; only environments without Crypto use a time/random/counter identity.
Each mounted viewer has a distinct identity, retained through reconnect. `randomUUID()` is
[secure-context-only](https://www.w3.org/TR/WebCryptoAPI/#crypto-interface), while
`getRandomValues()` remains available on LAN HTTP. Calling the former unconditionally reproduced
black surfaces on ordinary LAN HTTP before xterm, renderer selection, or the socket
started (HS2-3ZBQDG). This reproduces the reported appearance in actual WebKit; confirmation
on the maintainer’s exact physical-device origin remains a manual check. The previous renderer policy did not address that startup failure.
Lazy-module or runtime initialization failure now renders a readable terminal-local alert
instead of leaving an empty black surface. Disposed pending mounts never initialize. Partial
setup failures dispose allocated xterm, observers, listeners and scheduled work; a fresh mount
removes its owned error alert and restores the read-only preview accessibility state.
Real WebKit coverage uses a non-loopback HTTP origin, real PTY replay/live bytes, and painted
light glyph pixels against the dark row background across preview, magnified, dedicated,
resize, and reconnect paths. Actual device rotation/background checks remain in the manual
plan.

The same shared browser identity helper covers chat connections and turns, saved-chat
restoration, linked ticket readers, attachment drafts/batches/annotations, workspace visibility
groups, provider transfer operations, and the attachment metadata demo (HS2-76ZR5P). These
flows must work without `randomUUID` on ordinary LAN HTTP. A rename or reuse retains the
existing object/batch identity; a new object, drawing, transfer invocation, or attachment
batch gets a fresh identity, including after cancellation, deletion or failed execution.
Later eligible upload gestures reuse the latest human batch until a durable status boundary;
separate new tickets receive independent attachment batches.
Node-side migration/export temporary files continue using Node's native crypto API.
Consumer regressions pair isolated transitions with actual insecure-origin WebKit flows and
real ticket/attachment persistence; AI execution and native archive selection remain fixture
boundaries in that browser test.

A visible mounted fixed 80×24 surface is an active sizing claimant even though its grid preview is
read-only and never accepts keyboard input. This ensures entering the dashboard actually
resizes the PTY to the promised 80×24 contract rather than merely drawing an 80×24 xterm over
output that the TUI emitted for the drawer's previous size. Conversely, offscreen dashboard
cards do not mount a viewport or open a socket until intersection observation reaches them, so
an unpainted or hidden fixed-grid card cannot take sizing control. The matching preview is also
temporarily unmounted while its magnified interactive viewport owns the terminal, then restored
after dismissal. Interactive magnified terminals claim 80×24; dedicated terminals claim their fitted dimensions
whenever they are visible, independently of which app control owns keyboard focus. Finishing a
drawer drag or maximize publishes its final claim; clicking or focusing another control cannot
revert the terminal to a stale 80×24 size.

### 6.7.1 The fundamental constraint

A PTY has **exactly one size** (cols × rows) at any instant. Resizing it sends
`SIGWINCH`, and the program inside (claude, vim, a TUI) **reflows to that size** —
so resizing is disruptive and must be rare and deliberate. Meanwhile many
**viewports** may show the same terminal at once, each a different size:

- several views on **one** device (the drawer terminal, a dashboard tile, a
  magnified view — HS1's borrow-stack case), **and**
- views on **different** devices at once (a macOS window _and_ an iPhone).

You cannot give each viewport its own native size of the _same_ session: a single
PTY emits one size's worth of output, and an alternate-screen TUI was drawn for one
grid — it can't be losslessly re-flowed to another (only line-wrapped scrollback
can). So the model is **one arbitrated PTY size + graceful handling in every other
viewport** — the same reality tmux lives with. (If per-viewer native size is ever
truly needed, that's a _separate PTY per viewer_ — a different shell, not this
shared session — see §6.7.5.)

### 6.7.2 The model: the server arbitrates, viewports make _claims_

The server owns the PTY, so it is the single arbiter of its size — matching the
"server is authoritative" principle and, crucially, giving **one** coordination
point for local _and_ remote viewers. Each viewport registers a **size claim** over
the terminal WebSocket and keeps it alive with a heartbeat:

```
viewer → server:  { viewerId, cols, rows, focus: bool, visible: bool, interacting: bool, answersQueries?: bool }
server → viewers: { ptySize: {cols, rows}, drivenBy: viewerId, answeredBy: viewerId }   // on attach + broadcast on change
```

- On every attach, the server sends the **applied** size and its driver (`drivenBy` is null for
  the spawn size or a held size) as a size frame right after the initial binary replay, in both
  the in-process and the detached-broker paths. The decision channel reports only changes, so
  without this a viewer of a stable-size terminal (for example the non-claiming project-close
  preview) never learned the real grid and rendered the replay on an 80×24 fallback
  (**HS2-7Y1BQ2**). The frame shape is unchanged, so clients need no protocol change; an older
  broker that omits it only delays the size until the next change.

- `interacting` distinguishes a **genuine user interaction** (a tap/click, a focus gain, or a
  keystroke) from the steady heartbeat/geometry claim every viewport streams. Only an
  interacting claim advances the server's per-viewport interaction recency; a plain heartbeat
  keeps the prior value. Without this, two sizing-eligible devices' interleaved 5-second heartbeats
  would ping-pong "most recent focus" and thrash the PTY size, leaving the device the user
  isn't touching (e.g. a phone) rendering the other device's size (**HS2-3ZBQDG**).
- Interaction comes from DOM user events only: a pointer press, focus, `keydown`, `paste`,
  `input` (captured, because xterm stops the keys it handles), the phone key bar, and the paste
  action. xterm's `onData` is not an interaction. It also carries the emulator's automatic replies
  to the program's queries (cursor position, device attributes, focus reports), which every
  attached viewer sends. Counting those replies as keystrokes made a desktop drawer and a phone
  hand the size back and forth about once a second while both sat idle: each resize made the
  TUI query again (**HS2-1YX5VS**). Replaying input buffered across a reconnect is not an
  interaction either; the keys that produced it already were.
- A viewport opened by a user gesture (the page has transient user activation when it mounts)
  sends its first visible, eligible claim within 5 s as interacting, so opening a terminal on a
  device makes that device the authority. A passive mount (restoring a page) or a reconnect does
  not (**HS2-1YX5VS**).
- On the server, a viewport's first claim, a reconnect, and a sizing-eligibility gain are passive:
  they arm the focus-hold but never advance recency. Of the eligible viewports, the one with the
  newest interaction drives; ties prefer the current driver, then the earliest attached. A viewport
  that disconnects leaves its interaction time behind (the last 64 are remembered), so the
  authority that reconnects under the same id regains the size after the hold, while a passive
  viewer that reconnects stays passive (**HS2-1YX5VS**).
- A claim belongs to the attach connection that made it most recently. When an attach ends (a
  close, a dropped socket, or a revoked remote session), the server and the detached broker
  release only the claims that connection still owns, every viewer id it claimed included. A
  viewer that reconnected under the same id before its old socket ended keeps driving
  (**HS2-CCNRVW**).
- The server applies each size decision (the size frame to every viewer, then the PTY resize)
  while it still holds the arbiter, so decisions reach the PTY and the viewers in the order they
  were made. Before, two concurrent passes (a viewer's claim or release and the trailing
  re-decide that ends a focus-hold or rate limit) could apply in reverse order on a loaded host.
  The older size then landed last while the arbiter recorded the newer one as applied, so no
  later claim corrected it, and a zoomed Workspace Grid terminal stayed at another device's size
  (**HS2-AYVQ9Q**).
- A driver change that resizes nothing is still announced. When the new driver's grid is within
  the min-delta of the applied size (two Workspace Grid zooms at 80×24, or a survivor at the
  departed driver's grid), the arbiter records it as the applied size's driver without resizing
  the PTY and sends every viewer the unchanged size naming the new `driven_by` and `answered_by`,
  once. That includes a focus-hold takeover that lands on the trailing re-decide. Before, the
  old driver stayed `driven_by` (or the size became undriven once it left), the new driver's
  viewport never set `data-driving="true"`, and the earliest-attached viewer answered terminal
  queries instead of the driver. A lone focused viewer whose grid matches the spawn size drives
  it from its first claim. A hold with nothing focused keeps the driver it holds for
  (**HS2-G1ADYV**).
- **Exactly one viewer answers the program's terminal queries (HS2-0GZZHV).** Every attached
  xterm answers a query such as a cursor-position request (`ESC[6n`), device attributes, a mode
  or colour report, and reports focus changes. With several viewers the program read one reply
  per viewer, and a passive viewer's cursor position described its own grid rather than the
  PTY's. Each size frame now names the answerer (`answered_by`): the driver when it can answer;
  otherwise, while nobody drives, the **earliest-attached** live viewer that can. The arbiter
  already orders viewers by attach, and that choice never changes while the viewer stays
  attached, so an undriven terminal's answerer does not flap between idle viewers. A read-only
  preview, whose emulator emits no data, claims with `answers_queries: false` and is never
  chosen. When the answerer changes without a resize (a viewer attaching to an undriven
  terminal, or the answerer leaving) the server sends the unchanged size again naming the new
  answerer, so it starts at once and the old one stops.
  - Only the named viewer forwards the emulator's own data; every viewer's typed input is
    unchanged, and a grid tile, which takes no typed input (HS2-JQCGQF), forwards replies only
    when it is the answerer. The client tells the two apart by xterm's own label: xterm marks
    keyboard, IME composition, paste, and mouse input as user input when it emits them, and its
    parser replies and focus reports as not. The label is internal to xterm (pinned by a unit
    test against the installed version); without it, all data counts as typed input, so a later
    xterm can bring back duplicate replies but never drop a keystroke. DOM event timing is not
    used, because xterm emits IME composition input from a later timer.
  - The client fails open: before its first size frame, or while the server names no answerer
    (no viewer that can answer has claimed), it answers, so a lone viewer never leaves a query
    such as a shell's start-up device-attributes request unanswered. A server without
    `answered_by` lets its driver answer and every viewer answer an undriven terminal.
  - Replayed output (the attach replay, a tail, a lag replacement, or the output missed while
    disconnected) repeats the program's past queries; no viewer answers those. A reply is never
    buffered across a reconnect, because the query it answers belonged to the lost connection.
  - The server announces a decision before it resizes the PTY, and the viewer pump checks size
    frames before output, so the query a program sends in response to SIGWINCH always reaches a
    viewer after the frame naming its answerer. Before, the old driver could still answer it.
- The protocol retains the historical `focus` field name, but the web client uses it as
  **sizing eligibility**. Visible grid previews and visible interactive terminals are eligible;
  keyboard focus only controls input and never changes a terminal's local geometry
  (**HS2-KKE1PM**).

- `viewerId` is **per viewport, not per device** (`<clientId>:<paneId>`), so
  intra-device and cross-device viewports arbitrate uniformly — this _is_ the
  borrow-stack, generalized to every viewport everywhere.
- Claims are **leased** (reusing the claim/lease pattern, [05](05-ai-tool-plugins.md)
  §5.7): a viewport heartbeats; on disconnect (a phone that drops off Wi-Fi) its
  claim **expires** and the server recomputes size from the survivors — so a gone
  viewer never pins the PTY to its size forever. This is the piece HS1 never had.
- The server broadcasts the resulting `ptySize` to **all** viewers, so everyone
  agrees on the real size, and every viewer's emulator is sized for the most recently active
  viewer (§6.7.4, **HS2-MYFVBA**).
- A client treats a repeated `ptySize` that matches its current local grid as metadata,
  not a resize request. A genuine local-grid change keeps a marker on the reader's visible
  top line and restores that line after xterm reflows. Animated command output and steady
  size heartbeats therefore cannot pull a user who scrolled into history back to the live
  cursor (**HS2-CJBZPW**).

### 6.7.3 The sizing policy: interaction-follows, with hysteresis

Default policy (= tmux `window-size latest`, which is exactly the maintainer's ask —
"right-sized based on whichever device and view area had most recent focus"):

- **The PTY follows the size of the viewport the user most recently _interacted_
  with.** When interaction moves from the big macOS pane to the small iPhone
  view, the PTY resizes to the iPhone (after the guards below); when it returns, it
  resizes back. The interaction-recency tiebreak (advanced only by `interacting`
  claims — see §6.7.2) decides between two viewports that both believe they're focused,
  so one device's background heartbeats can never steal control (**HS2-3ZBQDG**).
- An interaction that lands before a viewport's socket opens, its first geometry pass settles,
  or it is reported visible (opening a zoomed Workspace Grid terminal focuses it at once) is
  deferred, not dropped, and then sent as a visible interacting claim. The zoomed terminal
  therefore takes over PTY sizing at its fitted grid on every zoom (**HS2-6179FV**). While
  that interaction is still deferred, every settled geometry pass and visibility change still
  sends its ordinary geometry claim, so a bottom-drawer terminal never stops reporting its
  grid and under-fills its frame (**HS2-KRQRWH**).
- A closed viewport socket no longer waits out its reconnect backoff (up to 8 s) while
  keystrokes are dropped silently. Typing, a pointer, focus, the page becoming visible,
  `pageshow`, or the network coming back reconnects a closed socket immediately (attempt
  reset, pending timer cancelled); a parked viewport is left to its owner's eviction
  (**HS2-KRQRWH**). Keystrokes typed while the socket is closed or still reopening are kept
  (bounded to the newest 64 KiB) and sent once it opens, so recovering never loses input
  (**HS2-A1R38J**).
- A terminal that ended closes its socket once, after its last output, with WebSocket close
  code 4000 (`terminal ended`): its child exited and its output drained, or it was killed.
  Attaching to an exited terminal that is still tracked replays it and reports its size, then
  closes the same way. The viewport keeps the output shown (`data-connection="ended"`), drops
  typing, and never reattaches, from its backoff or any of the triggers above, parked or not.
  Any other close stays reconnectable. The Vite bridge and peer gateway pass 4000-4999 close
  codes through (**HS2-QWT94V**). On Windows, ConPTY keeps its output pipe open until the
  pseudoconsole closes, so the terminal closes its pseudoconsole once its child exits; the
  drain then reads ConPTY's final frame and EOF, and the socket closes the same way
  (**HS2-KKZM5Q**).
- A socket that stays OPEN but stops carrying traffic is treated as dead too. After its attach
  preamble (replay, then size), the server sends `{"terminal_liveness":1}` and answers each
  `{"terminal_ping":n}` with `{"terminal_pong":n}`; both the direct and broker paths answer
  probes themselves, so a probe never reaches the PTY. A viewport probes on its 5 s heartbeat
  only after that hello, so an older server never sees a probe as input. When no frame has
  arrived for 15 s, or the user types on a socket that silent, the viewport abandons the socket
  without waiting for `close()` (which can hang on a half-open connection) and attaches a fresh
  one; anything typed meanwhile is sent once it opens. This fixes a drawer terminal frozen on stale output that ignored typing after sleep or a
  network change, while a freshly mounted grid tile of the same session worked (**HS2-51HQ3S**).
- Typing after a quiet spell confirms the socket first. When nothing has arrived for 3 s, a
  keystroke is held (`data-input-held`) and the viewport sends an immediate
  `{"terminal_ping":n}`. Any reply releases the held input in order, and later keys queue
  behind it. If no frame arrives within 2 s, the viewport abandons the socket and the fresh
  one replays the held keys when it opens. Keys typed into a half-open socket are therefore
  delivered rather than lost before the 15 s stale window notices (**HS2-J52ZJ7**). A server
  without the liveness hello is never probed.
- A slow direct viewer can still send input while its initial replay is blocked. The direct
  WebSocket reads input independently of the writer, which sends replay, applied size, and the
  liveness hello in order before queued replies and live output (**HS2-KKYBCD**).
- Activating the read-only dashboard counts each visible fixed 80×24 tile as that
  PTY's local sizing claimant. A grid tile cannot accept keyboard input, but entering
  the terminal-specific surface is still a deliberate request to render its TUI at
  the grid contract rather than at an obsolete hidden-drawer size.
- **An actively-used viewport's size is locked in** — a background device
  cannot resize the PTY out from under someone mid-keystroke. To change the size,
  interact with its terminal (which transfers the size).
- **When no eligible viewport remains, hold the current size** (don't resize on mere
  visibility changes) — glancing at a terminal from a second device must not reflow
  it.
- **The authority leaving self-heals at once.** When the driving viewport disconnects, the
  eligible survivor with the newest interaction drives immediately (no hold). If the departed
  authority reconnects and nobody interacted elsewhere meanwhile, it takes the size back once
  the focus-hold confirms it stayed (**HS2-1YX5VS**).

**Anti-thrash guards** (named so implementation has targets; tune later):

- `SIZE_FOCUS_HOLD_MS` (~500 ms, retaining the protocol's historical name) — a newly
  eligible viewport must remain eligible this long before its size is applied. The terminal
  decides again when the hold ends, so the takeover lands without waiting for another claim
  or heartbeat (HS2-G4C082). The hold is timed from a candidate's first interaction: repeated
  interacting claims from the same pending candidate (steady typing) do not restart it, while a
  focus gain or a different candidate does. Typing sends an interacting claim at most every
  250 ms (`TERMINAL_INTERACTION_CLAIM_INTERVAL_MS`, under the hold), so a device typed into after
  another device's interaction reports the newer interaction before that takeover lands. Before,
  typing was throttled to one claim a second, so alternating between two devices within a second
  left the size on the device touched first (HS2-MYFVBA).
- `SIZE_MIN_DELTA` (≥2 cols/rows) — ignore sub-threshold differences.
- `SIZE_RESIZE_MIN_INTERVAL_MS` (~100 ms) — rate-limit actual PTY resizes to ten per
  second. A change inside the window is deferred, not dropped: the terminal decides again
  when the window ends, so the last size of a burst lands without waiting for a viewer's
  heartbeat (HS2-GSRZX6). Browser viewports coalesce layout work to one geometry claim per
  animation frame, driven by their `ResizeObserver`, with no delayed re-settle claim. A pointer
  drag holds geometry until release: the drawer's own drag holds its terminals, and a sidebar rail
  drag holds every terminal. Each refits and claims once when the drag ends, because a refit
  reflows the whole scrollback and the resized program redraws, which made a drag choppy
  (HS2-85Y420).

**Alternative policies (configurable per terminal), for when interaction-follows isn't
wanted:**

- `smallest` — size to the smallest _visible_ viewport so everyone sees the whole
  screen without scroll (tmux's default; good for "we're both watching").
- `largest-visible` — one big screen drives; small screens observe (scroll/scale).
- `pinned` — a fixed size the user sets; all viewports letterbox/scroll. Good for
  recording or maximum stability.

Recommend **`focus` as the default** (it's the described need) with the guards
above, and expose the alternatives as a per-terminal setting.

### 6.7.4 Rendering when a viewport ≠ the PTY size

**One grid for every viewer: the most recently active one's (HS2-MYFVBA).** The maintainer's
rule: "we should always keep the scrollback buffer sized for the mostly recently active version of
a terminal. the active one should switch based on the device that is active (interactive with most
recently) and the terminals actively being viewed. it should be the same regardless of platform".

- The **active viewer** is the viewport the server's arbiter names as `driven_by`: of the viewers
  actively showing the terminal (visible and sizing-eligible), the one with the newest genuine
  interaction (§6.7.2, §6.7.3). The PTY takes its fitted grid.
- Every **other** viewer's emulator mirrors the PTY's cols × rows. A PTY grid larger than the
  viewer's own fit is scaled down to fit it, anchored top-left; a smaller one is shown unscaled and
  never enlarged. The viewer keeps measuring its own fit (a dedicated drawer or focus terminal's
  fitted grid, a phone's 80×M, a magnified card's 80×24) and keeps claiming that grid, so a tap,
  click, focus or keystroke makes it the active viewer and it refits to its own space after the
  focus-hold. Its heartbeats stay passive and never take the size.
- When the active viewer stops viewing (its view is hidden or parked) or detaches, the next most
  recent viewer still showing the terminal becomes active at once, and every remaining mirror
  follows the new size frame.
- A frame with no driver (the spawn size before the first claim is decided, or a held size) keeps
  each viewer's own fit, so a lone viewer never flips to the spawn grid and back.
- A replay follows the same rule. A viewer that is not the active one (by the last size frame it
  received) resizes its emulator to each replayed ConPTY resize report (`CSI 8;rows;cols t`) before
  that repaint is parsed, as it would have live. A warm viewer that was offline while the active
  viewer changed therefore reconnects without its replayed repaint scrolling away; the size frame
  after the replay then sets the current grid. A Unix replay carries no in-band resize and is
  parsed unchanged.
- The viewport reports `data-mirroring="true"` while it mirrors, beside `data-driving`,
  `data-pty-size` and `data-grid-size` (which then equal each other).
- The behaviour is identical on macOS, Linux and Windows. It matters most on Windows: ConPTY
  answers a resize with a full-screen repaint in absolute rows of its own grid (`CSI H`, one
  erased row per PTY row joined by CRLF, then an absolute cursor move). An emulator shorter than
  the PTY scrolled that repaint's top rows away, so a second viewer showed a blank screen after
  Clear Terminal (the `terminal-shared-clear` second-client failure). A Unix TUI drawn for the
  PTY's grid mis-rendered the same way.
- This supersedes the earlier rule that every interactive viewport keeps its own fitted grid
  while another viewer drives (HS2-KKE1PM). Keyboard focus moving to a toolbar, editor or another
  app control still never changes a terminal's geometry: only the active viewer's identity does.
  Fixed 80×24 claims remain limited to workspace and drawer grid tiles, which already mirrored
  the PTY grid when another viewer drove (HS2-JQCGQF).
- A scaled mirror's pointer hit-testing is approximate; the press that lands on it makes it the
  active viewer, which refits it at scale 1.

**Mobile 80×M (HS2-Z84F78, HS2-S708S3).** On a phone-width viewport (`isMobileViewport`, the same
1024px breakpoint as the single-column layout) a dedicated interactive terminal keeps a
fixed column count — the canonical **80 columns** by default, so line wrapping matches every other
device — and chooses **M rows to fill the available height**, scaling the whole grid to fit the
phone width. The text ends up small (80 columns on a ~390px screen), which is the deliberate
default trade for consistent width; the phone text-size control below trades columns for larger
text.
The magnified/full-screen terminal drops its 5:3 aspect and fills the screen with a scaled 80×24 grid. The dedicated
drawer terminal applies the fixed-80-column DOM render path within the drawer's available
height. It resizes the PTY to 80×M, width-fits the physical grid, and reclaims sizing with the
final measured row count rather than the provisional 80×24 size. The xterm layout root expands by
the inverse of that physical scale, keeping its vertical scrollbar on the visible right edge instead
of stranding it inside the terminal (HS2-QBMVFQ). Read-only grid preview tiles
deliberately remain uniform 80×24, 5:3 cards: they are glanceable non-input surfaces, not the
phone's interactive terminal.

**Touch scrolling (HS2-KFBRSB).** Every interactive terminal (dedicated drawer, focus mode, and
magnified) scrolls with a one-finger vertical drag, followed by a short momentum glide; a new touch
stops the glide. Pixel movement is converted to whole rows at the rendered (fitted) row height:
normal-buffer scrollback moves the viewport, while an alternate-screen app (nano, less, vim)
receives up/down arrow keys (honoring application cursor mode), the same as xterm's desktop wheel. A
touch that moves less than 8px is a tap, which still focuses the terminal and opens the keyboard.
Scaled grid previews never scroll.

**Phone terminal key bar (HS2-CKS78M, HS2-RS96EJ).** While a phone terminal (drawer focus mode or the magnified
terminal) has the soft keyboard up, a key bar sits directly above the keyboard. Its main row fits a
390px phone without scrolling: an ellipsis button labelled **More terminal keys**, Esc, Tab, sticky **Ctrl** and **Alt**, and the four arrows
(Lucide `arrow-*`). **More terminal keys** swaps in a scrolling row with Shift, Home, End, PgUp, PgDn, and F1–F12, and
the row resets to its leading edge when toggled. A modifier tap cycles _once_ (applies to the next key,
including a character typed on the soft keyboard, then clears) → _locked_ (marked with an underline;
stays on) → off; leaving focus mode or closing the magnified terminal clears modifiers and the extra row.
Its compact dark groups are owned by the app so More can stay sticky inside the horizontally scrolling
bar; the ordinary row still fits at 390px (HS2-2TN51D).
Keys use xterm sequences: application-cursor-aware arrows and Home/End, `CSI 1;m` modifier forms, SS3
F1–F4, `CSI n~` for F5–F12/PgUp/PgDn, Shift+Tab as `CSI Z`, Ctrl+letter control codes, and an ESC
prefix for Alt. The bar's buttons are never focusable and a capture-phase `pointerdown` guard keeps
focus in the terminal, so tapping a key never dismisses the keyboard.

**Phone terminal copy and paste (HS2-FRB545).** xterm's surface cannot be natively selected by touch
and its hidden input offers no Paste callout, so phone terminals expose explicit **Copy** (Lucide
`copy`) and **Paste** (Lucide `clipboard-paste`) actions. With the keyboard hidden they sit beside the
text-size control: a Copy/Paste pill in drawer focus mode and two buttons in the magnified terminal's
top toolbar. With the keyboard up they live in the key bar's More row as a Clipboard group after the
modifiers (the main row stays unchanged and fits 390px).

- **Copy** snapshots the active buffer (scrollback plus screen; soft-wrapped rows rejoined, row padding
  and trailing blank rows trimmed) into the _Copy terminal text_ sheet: a native read-only text view
  scrolled to the newest output, where long-press selection works. **Copy** writes the selection, or
  all the text when nothing is selected, then closes the sheet and toasts what was copied (lines
  counted). It uses `navigator.clipboard.writeText` and falls back to selecting within the sheet's own
  field plus the legacy copy command (plain-HTTP LAN origins have no async Clipboard API). **Done**
  closes without copying. Each opening takes a fresh snapshot with no stale selection.
- **Paste** reads `navigator.clipboard.readText()` and sends the text through xterm's paste path, so
  bracketed-paste mode and newline normalization (`\n` → `\r`) match a desktop paste. Sticky key-bar
  modifiers never apply to pasted text and stay armed for the next typed key. An empty clipboard
  sends nothing and toasts that the clipboard is empty. When the read is denied or the API is
  unavailable, the _Paste into terminal_ sheet opens with a focused, empty field and a reason-specific
  hint; the user pastes with the platform callout and submits **Paste** (sent to the terminal the
  sheet was opened from, which regains focus) or **Cancel** (sends nothing).
- Desktop layouts render none of these controls; xterm's own mouse selection and keyboard copy/paste
  shortcuts are unchanged.

**Touch tablets at desktop widths (HS2-5DHHPV).** A touch tablet in landscape (1024px or wider)
uses the desktop layout, where xterm offers no touch selection or Paste callout. When the primary
pointer is coarse (`(pointer: coarse)`, tracked live), the desktop chrome gains the same Copy and
Paste actions:

- The terminal drawer rail shows native **Copy** and **Paste** buttons in its end group, before
  Hide drawer, while a terminal tab is selected.
- The magnified terminal's footer adds them beside More actions. It keeps the desktop identity and
  the open-in-drawer button.

The long-press edit menu below works at every width. A mouse or trackpad desktop, including a
tablet with a trackpad attached (fine primary pointer), keeps its existing clipboard toolbar layout.

**Long-press terminal edit menu (HS2-KKP8YJ).** Holding one finger still on any interactive
terminal for 500 ms selects the word under the finger, and lifting opens a small edit menu where the
finger lifted (HS2-EYR96N). This covers a drawer terminal in or out of focus mode and a magnified
terminal. The menu is a context-mode Kerf `PopupMenu`:

- **Copy** (Lucide `copy`) appears only when the press left a selection. It writes that selection to
  the clipboard (async Clipboard API, else the off-screen legacy copy) and toasts the line count.
- **Copy Text…** (Lucide `text-select`) opens the Copy sheet above.
- **Paste** (Lucide `clipboard-paste`) runs the Paste path above, including its denied/unavailable sheet.

The menu acts on the terminal it was opened over. An outside touch, Escape, or choosing an item dismisses it.
Escape works even while a focused terminal holds the keyboard, and that Escape never reaches the shell
(HS2-B06X7Y); with the menu closed, Escape is the terminal's again.

**Desktop terminal copy (HS2-RJRRSF).** Select terminal text and use Command-C or Ctrl-C on the
viewing device, or right-click a selected terminal and choose **Copy** from the same edit menu.
Both gestures write the selected text to the viewing device's clipboard for local and remote
projects. Right-click with no selection keeps the browser context menu. Ctrl-C without a terminal
selection still reaches the shell.

**Touch text selection (HS2-EYR96N).** The long-press is also how a phone selects a range of
terminal text directly, using xterm's own selection (the same highlight and text a desktop mouse
drag produces):

- The hold selects the word under the finger (xterm's word separators plus whitespace). A hold on a
  blank or separator cell selects nothing, and the menu then offers only Copy Text… and Paste.
- Keeping the finger down and dragging extends the selection from that word to the cell under the
  finger, forward or backward and across rows; the held word always stays selected.
- Holding the drag within one row of the top or bottom edge (or past it) auto-scrolls the scrollback
  toward that edge, faster the deeper the finger is (8 to 48 rows per second), and the selection keeps
  extending into the revealed rows; leaving the band or lifting stops it. The scrolling is a local
  animation-frame loop with no network traffic (HS2-4BARC8).
- The selection stays after the lift and after Copy. The next touch on the terminal clears it, as
  tapping elsewhere does in text.
- Cells are mapped from the rendered `.xterm-screen` rectangle, so CSS-scaled (magnified or column
  mode) terminals select the cell under the finger, and scrollback offsets are included.

The gesture coexists with finger-drag scrolling (HS2-KFBRSB):

- Drifting more than 10px before the hold completes cancels it, so a drag scrolls and never selects.
- A second finger or an early lift also cancels it, so a quick tap still focuses the terminal.
- After the hold completes, the rest of that touch extends the selection and never scrolls.
- The lift that ends the hold is cancelled, so it does not also tap-focus the terminal, enter
  focus mode, or raise the keyboard.
- Android's native long-press context menu is suppressed while the finger is down.
- Interactive viewports set `-webkit-touch-callout: none` so iOS does not add its own callout.

Read-only grid previews never open the menu.

**Phone magnified terminal chrome (HS2-WMN626).** On a phone the magnified terminal overlay is
positioned from the live `VisualViewport` (offset and size), so presenting the virtual keyboard
shrinks it and scales the same 80×24 grid into the visible area above the keyboard instead of leaving the
terminal behind it. It is full-bleed on the terminal background color (no inset ring or dimmed
scrim), and a full-viewport backdrop in that color blacks out the app behind it, so nothing shows in
a gap between the shrunken terminal and the keyboard. Unlike the desktop scrim, tapping the overlay
outside the terminal never dismisses it; Close does (HS2-SB1FSQ). It pads for the device safe areas (dropping the bottom inset while the keyboard covers it),
and clips rather than scrolls its scaled xterm root so a focus scroll or touch cannot pan the
terminal sideways off screen. The card footer becomes a **top toolbar** carrying **Close**
(Lucide `x`), the terminal identity, Copy and
Paste (HS2-FRB545), and the actions menu. The identity leads with the terminal's own name and shows
its project as a smaller subtitle, so at 390px it names the terminal rather than truncating inside
the project name. There is no separate open-in-drawer button on the phone: **More actions → Open**
and tapping the identity both open the terminal in its project drawer (HS2-8NQRJB). The toolbar is
shown only while the
keyboard is hidden; keyboard visibility is inferred when the unscaled visual viewport is more than
120px shorter than the layout viewport (pinch zoom is not mistaken for a keyboard). The magnified
grid stays 80×24 even if a different column choice is saved for the dedicated drawer. Wider
viewports never render this chrome. The phone **dedicated drawer** terminal's focus mode carries
the same text-size control (`a-large-small`) at the top-left, mirroring the top-right Exit pill and
hidden while the keyboard is presented; that drawer control cycles its saved column choice
without changing the magnified grid (HS2-ZSFAHF).
The floating text size, Search, Copy, Paste, and Exit controls use Kerf glass backing for legible
idle icons and text over both light and dark terminal output (HS2-TDWK2Q).

**Tap-only focus in the mobile layout (HS2-YD7RZ7).** Below the desktop breakpoint, focusing a
terminal raises the on-screen keyboard and enters focus mode, so only the user's own tap on a
terminal (or tap in a drawer AI-chat composer) focuses it. Opening the drawer, selecting a drawer
tab, opening a terminal from a menu, connecting, refitting, and finishing a drawer resize never
move focus there. Wider layouts keep the default-focus behavior described for the drawer.

### 6.7.5 Escape hatch: a per-viewer _separate_ terminal

When someone genuinely needs a natively-sized terminal on each device
simultaneously, that's **not** one shared session — it's **separate PTYs** (the
multi-terminal model, HS1 §22.17). Each is its own shell/program at its own size,
no arbitration needed. Hot Sheet supports both: _share this terminal_ (arbitrated,
this section) vs _open my own terminal_ (independent). The arbitration only governs
the shared case.

### 6.7.6 Why this beats HS1

HS1's protocol (§22.9) let any client send `{resize, cols, rows}` and took
"max-of-attached or last-resized" — an implicit, race-prone consensus with **no
notion of focus, no leases, and no remote testing**. A small remote either lost to
a bigger local viewport or won by a last-write race and shrank the desktop
unexpectedly, and a dropped remote left a stale size. Moving to **server-arbitrated,
leased, focus-follows** claims fixes all three: intent (focus) drives size,
disconnects self-heal, and one arbiter means local and remote behave identically.

### 6.7.7 Per-terminal shell history

Interactive bash, zsh, and fish sessions default to machine-local history isolated by
checkout/project and terminal id. Two terminals therefore do not silently share recall,
and one project's commands do not enter another project's history. A local-only terminal
preference may explicitly inherit the user's normal global shell history when that is
more useful. The terminal host owns shell-specific environment wiring and persistence;
no history path or command content is committed to a ticket store. The built host hashes
the checkout path and terminal id into stable machine-local identities: bash and zsh use
separate `HISTFILE` paths under the Hot Sheet home, while fish uses a separate durable
`fish_history` session name. Project Settings → Terminals exposes the local-only **Use my
global shell history** opt-out; it affects newly created terminals and persists as
`terminal.inherit_global_shell_history` in
`<project-root>/.hotsheet2/settings.local.json` (HS2-A5V801).

### 6.7.8 Terminal memory limits

Three machine-wide limits bound terminal memory (HS2-Y5DYC0). They live in the global settings
scope (`${HOTSHEET_HOME}/settings.json`), so every project on the machine shares them:

| Setting key               | Controls                                                                                | Accepted range    |
| ------------------------- | --------------------------------------------------------------------------------------- | ----------------- |
| `terminal.history_lines`  | xterm scrollback of a dedicated terminal; a magnified card keeps a fifth (at least 200) | 100–100,000 lines |
| `terminal.replay_bytes`   | the server's per-terminal replay buffer, sent to a reattaching viewer                   | 64 KiB–64 MiB     |
| `terminal.warm_terminals` | kept-alive terminals that stay warm out of the page (§6.7 parking)                      | 0–64              |

**Editing.** App Settings → **Terminal memory** edits them; a choice saves at once, and
**Default** clears the explicit value. The page lives under App Settings rather than Project
Settings → Terminals because the HS2-S1184P storage-scope rule keeps project categories
per-project. Headless parity is `hotsheet-cli settings set <key> <value>`: these keys default
to `--scope global`, refuse a project scope, and are range-checked. The server route is
`GET`/`PUT /terminal-limits`. It reports `physical_memory_bytes`, the memory-derived
`defaults`, the explicit `configured` values (`null` when unset), and the `effective` values.
A `PUT` replaces all three limits, and an out-of-range value is refused with 422. The client
announces a rejected save once through the app toast and keeps its error beside the controls
through the recovery read. Read failures stay inline (HS2-Z10CYV). The client
loads the limits once per server origin, not once per project tab, so switching between open
projects never refetches them ahead of the cached switch's first paint (HS2-8YHY6V).
After a headless replay or history change, the CLI calls each discovered running server's
`POST /terminal-limits/reconcile` route, which rereads the global file and resizes live PTYs.
Without a running server the saved setting applies at the next launch. If a live broker rejects
the resize, the CLI warns while retaining the saved setting; its existing PTYs keep their old
buffers until that broker restarts (HS2-1HYDSY).

**Memory-aware defaults.** Browsers expose no usable memory signal: Safari has none, and
Chromium's `navigator.deviceMemory` is rounded and capped at 8 GB. The server therefore
reads the physical memory itself (`sysconf` on Unix) and derives each unset limit from it:

| Physical memory | History | Warm terminals |
| --------------- | ------- | -------------- |
| unknown         | 5,000   | 12             |
| under 8 GB      | 2,500   | 6              |
| 8–16 GB         | 5,000   | 12             |
| 16–32 GB        | 10,000  | 16             |
| 32 GB or more   | 20,000  | 24             |

An xterm buffer costs about 12 bytes per cell, so 5,000 lines at 120 columns is about 7 MB
per live emulator. Those defaults describe the server's machine. A client on another device
(non-loopback origin) or on a phone (larger screen side under 1024 px) instead keeps 5,000
lines and 12 warm terminals, or 2,500 and 4 on a phone, for any limit not set explicitly.
An explicit setting always wins on every device. Until the limits load, or on a server
without the route, clients keep the 5,000-line and 12-terminal values.

**Sized together.** An unset replay buffer is the effective history times 192 bytes per
line, clamped to 256 KiB–8 MiB. A reconnect therefore restores about what the client keeps,
where the old fixed 256 KiB restored far fewer lines of a redraw-heavy TUI. A new terminal
takes the replay size at spawn; the detached broker receives it on `open`, and an older
peer that omits it keeps 256 KiB. Saving a new limit through `/terminal-limits` also resizes
each running PTY's replay buffer, including broker-hosted terminals. Shrinking evicts old
output at a parser-safe boundary; growing retains future output without recovering bytes
already discarded. An older detached broker that does not recognize the resize operation
keeps its current running buffers until restarted. Mounted dedicated and magnified emulators
update their scrollback limit when history changes, without remounting; a scaled preview still
keeps no duplicate scrollback. Lowering the warm-terminal limit evicts extra parked terminals
immediately (HS2-ZWVDTZ).

### 6.7.9 Attach replay negotiation

A cold attach used to send the whole replay buffer as one uncompressed WebSocket frame, and
nothing painted until it had fully arrived. At the 3.84 MB default for 20,000 history lines,
that took about 20 s on a slow cellular link (HS2-K93QHA; measured with
`npm run profile:terminal-replay`, see [the responsiveness profile](22-ui-responsiveness-profile.md)).
A viewer now negotiates its replay on the attach URL:

| Parameter           | Meaning                                                                                     |
| ------------------- | ------------------------------------------------------------------------------------------- |
| `replay_protocol`   | `2` opts in to announced replay frames. Without it, every other parameter is ignored.       |
| `replay_max_bytes`  | The most replay the viewer keeps: its scrollback plus one screen, times 192 bytes per line. |
| `replay_encoding`   | `deflate-raw` when the browser can decode it (`DecompressionStream`).                       |
| `resume_from`       | On a reconnect: `<stream>:<offset>`, the output position the viewer has applied.            |
| `replay_tail_bytes` | Send this much of a large first replay first (32 KiB from a non-loopback host).             |

An opted-in server sends `{"terminal_frame":{"kind","encoding","bytes","stream","end_offset"}}`
before each replay payload. `kind` is `replay` for the attach's first replay, `replace` for a later
snapshot that replaces the emulator (a lag resync), `resume` for missed output appended on a
reconnect, and `tail` for the end of a large first replay sent ahead of it. `bytes` is the uncompressed length. `stream` (16 hex digits) identifies this PTY's
output, chosen when it spawns, and `end_offset` counts every byte it has produced up to the end
of the payload. A PTY reopened under the same terminal id gets a new `stream`, so an old offset
never resumes into different output. The server trims the
replay to `replay_max_bytes` at the same parser-safe boundary its replay buffer uses, and
deflates it when it is at least 1 KiB. Compression runs off the async workers. Live output is
never framed or compressed. Measured ratios were about 10x for agent transcripts, 5x for Git
logs, and 1.3x for dense random text.

**Resume on reconnect.** The viewer tracks its position: an announced payload sets it, and
each live output frame adds its length. A reconnect sends that position as `resume_from`. When
the stream matches and the terminal still retains every byte after the offset, and the gap is no larger
than `replay_max_bytes`, the server sends only those bytes as `resume` and the viewer appends
them without resetting the emulator. Otherwise it sends a full capped `replay`, which resets the
emulator as before. A dropped connection therefore costs only the output it missed, not the
whole replay again. The detached broker's `scrollback` frame carries optional `stream` and
`end_offset` fields for this; an older broker omits them, which disables resume (the viewer
sees no position), and an older server ignores them. Measured on the profile's phone, a
reconnect after a dropped socket received 0 replay bytes and was live again in about 0.56 s on
the slow profile, most of it the first 250 ms reconnect backoff; before, it re-sent the whole
replay (1.7 to 4.5 s after the cap and compression, 20 s originally).
A dedicated terminal never fits its grid to an element that has no layout size, for example
for a moment during the reconnect. Fitting that zero-size element proposed an 11×7 grid, and the
reflow left the emulator scrolled above the bottom, so output after the resume no longer
followed (HS2-RF6YQW). It keeps its grid and fits again once the element is laid out.

**Tail first.** A viewer on a non-loopback host (a phone or another computer reaching the
server over the network) asks for `replay_tail_bytes=32768`. When the capped first replay is
more than twice that, the server sends a parser-safe 32 KiB `tail` first, then the whole replay
as a `replace`, both before any live output and both at the same stream position. The tail
paints at once while the rest transfers; the whole replay then resets the emulator in one
parser write. A reader who has already scrolled up into the tail keeps the same distance from
the bottom across that replacement. Resumes, lag replacements, and small replays are never
split, and a loopback viewer (the desktop app) skips the tail because parsing the whole replay
locally is faster than parsing it twice. A tail can start inside a full-screen program's state
(for example its alternate screen); the whole replay that follows repairs it within the same
transfer. `mountTerminalViewport` accepts `progressiveReplay` to override the host default.
Measured on the profile's throttled phone, first paint on the slow profile is now 0.5 to 0.8 s
for every workload and ring size, including dense text (4.5 s after the cap and compression
alone), and the whole replay arrives 0.5 to 4.3 s after mount.

The viewer applies frames strictly in server order: a compressed replay decodes
asynchronously, and later frames wait behind it. A payload that fails to decode, or decodes to
the wrong length, abandons the socket and reattaches. Both the direct and broker paths frame
replays in the server. The local web bridge forwards only
these parameters to the authenticated upstream. Compatibility runs both ways: an older server
ignores the parameters, and the viewer treats its unannounced binary frame as an identity
replay. An older viewer never opts in and keeps the legacy frames, including the
`{"terminal_replay":"replace"}` control.

## 6.8 Notes, reader mode & editing

> **Web implementation shipped** (HS2-F3SS63). Keep HS1's reader mode + feedback
> concepts, but unify and enlarge them. Native-client parity and the local feedback-draft
> overlay/submission lifecycle remain separately tracked.

When the provider supports notes, the Notes section always presents a visible **Add
note** action—even when the ticket has no existing notes. Creating the first note must
not depend on recognizing an icon-only section-header shortcut. Activating it appends
the focused composer after the existing note list, beside the bottom action that opened it.
For a regular note, leaving that composer creates a nonempty draft. A 10-second typing pause
does the same while the composer is still focused; **Add Note** saves immediately and **Cancel**
discards it. Repeated blur, timer, and submit events create only one note. When the provider
supports deletion, clearing an existing regular note and leaving its editor deletes it after trimming. Feedback replies and prompts
keep their explicit actions (HS2-YMNGRH).
In a phone reader, pressing a ticket reference keeps the note composer focused until the
click. The click moves focus to the link. The composer blur saves the note once to its
original ticket as the referenced reader opens. Releasing the press away from the link
leaves the draft focused (HS2-SWSSGB).

**Five note kinds, one rendering rule.** A note's `kind` ([02](02-ticket-storage.md)
§2.6 — `regular` / `activity` / `feedback_needed` / `feedback_draft` / `status`) determines how
it's shown, **not how the view was opened** (HS1's inconsistency: the same note
rendered as an editable feedback form when opened via "Provide feedback" but
read-only when opened via the reader icon). In HS2 there is **one reader mode**, and:

Stored note cards in the sidebar and ticket reader offer the same **AI fix this note**
action from a visible overflow button, right-click, the Context Menu key, and
Shift+F10 (HS2-5E8Y9R). A centered dialog asks what is wrong, with Formatting is broken,
Duplicated text, Wrong section, Something else and an optional multiline description.
Continue requires a specific preset or nonblank details. Cancel discards the draft.
Continue rechecks the selected ticket and note, requests deterministic note-doctor findings,
and opens the project's configured AI conversation with the reported problem and focused ticket context (HS2-W3SJDZ). When the
AI's proposal is ready, the conversation itself shows the proposed changes after the
last message and asks what to do, in the same card as the app's other AI questions;
there is no separate review popup, and the conversation stays centered (HS2-YP9WXV).
A human reviews the before and after text, kind, confidence, and any unavailable
operation. In the After text only the added or replaced words are highlighted (a yellow
mark that is also underlined, so the change does not rely on color alone); removed text is
visible in Before. The comparison is a bounded word-level diff: it keeps line breaks,
indentation and Markdown characters literal, diffs CJK text per character, never splits an
emoji, and marks the whole differing middle of a very large rewrite rather than slowing down
(HS2-P4ZW5Q). The person then chooses **Close Without Applying** (ends the repair and closes the
conversation; the note is unchanged), **Discuss** (the question steps aside and the
composer takes focus; after the AI's next reply the question returns with the newest
proposal, keeping the last one when the reply is prose), or **Apply Changes** (saves,
then closes the conversation). Apply Changes is absent when the proposal cannot be
applied or the ticket changed. The update uses the ticket's optimistic token; a changed ticket needs
a fresh proposal. The proposal cannot create a response or alter ticket-wide
fields. It may propose `response_to` to link this existing note to an earlier request
on the ticket, or `null` to remove a wrong link. The preview applies that link to the
note itself. It names the reason when the source lacks `note_response_link`, the note
is not regular, or the target is not an earlier request (HS2-J4G9GB). Providers that
cannot apply a proposed operation explain it in the preview.

The same stored-note menu offers explicit **Change type**, **Edit timeline summary**
for activity and status notes, and **Correct confidence** (HS2-Q0GWXT). Each opens
a confirmation dialog; an empty summary or confidence clears that value. A type
change that closes an unanswered feedback request is called out before saving,
and a request with linked responses cannot change type. Unsupported provider
actions stay visible with a reason. Saves use the optimistic token and retain the
original author and response links. When an unrelated write has advanced the token,
the client refetches and resends the chosen value for that note unless the server
already holds it, so the dialog never reports a correction it did not write; the
confirmed value wins over a concurrent change to the same note field (HS2-WZSFHK).
The dialog keeps an unsaved type choice in its
state, so a re-render such as a window resize does not reset it (HS2-6T8C1D).
The note editor stays in front as its reader moves between the phone stack and
the desktop modal. It keeps unsaved type, summary, confidence and response
choices through the transition and writes them only on Save (HS2-SC6TP0,
HS2-XDEJ8N). Dismissing a notification inside a note editor leaves the editor
open. Escape and the editor's own Close control dismiss it.

**Link as feedback response** (HS2-J4G9GB) opens the same dialog with a picker of the
ticket's feedback requests created before the note, plus **Not a response** to remove
an existing link. Saving links the note itself, so its request closes without a new
note. The item stays visible but disabled with a reason in three cases: the source
does not support `note_response_link`, the note is not regular, or no earlier
request exists. The picker is controlled, so a re-render or resize keeps the unsaved
choice.

Note cards use the canonical spacing ladder: a 16px card inset, 8px between ordinary
card regions, and 4px inside connected icon/metadata and inline-feedback clusters. The
quieter Activity variant uses an 8px block / 16px inline inset with 4px between its
regions. Fixed action targets, choice indicators, and glyphs remain explicit geometry
(HS2-4Y6SM9).

The inspector and reader initially render the newest ten cards in chronological order
(HS2-7G2YV1). **Show 50 earlier notes** above the list reveals one older batch at a time,
with the actual count on the final smaller batch. The Notes heading still counts the
full list, and related AI feedback remains grouped with its parent. An explicitly
targeted note or an open editor, reply or conflict remains available in its owning view.
The existing ticket read contains the full note data. Revealing older cards uses that
data without another request and keeps the existing notes and drafts in place.
Minimizing and restoring a reader keeps its expanded range within the same app session.

Thumbs feedback on an AI-authored **note** remains a regular, auditable ticket note with
a persisted `feedback_for` source-note id and structured rating metadata. Older and external-provider notes use the
exact `AI feedback for note:<id>:` prefix as a compatibility link. The Notes list groups it under the
referenced parent, hides it by default, and offers a keyboard-accessible, small and quiet **AI
Feedback** disclosure (Kerf `Disclosure` in its embedded compact variant) only when that
parent has ratings. Its 14px arrow alone shows open or closed (HS2-ZGVG8T, HS2-1KEW3C). Multiple
ratings are separated below the parent body. A rating with a missing parent, malformed
prefix, or a non-note target remains visible in the flat list. This works after reload
and provider sync because the relationship is persisted. Git-backed
note deletion removes a parent's associated ratings; external providers currently do
not offer note deletion through Hot Sheet. A thumbs rating does not answer or reopen a
separate `feedback_needed` exchange.
The disclosure and its expanded notes sit directly in the parent note flow without a
second outlined or padded container; only later feedback notes have separators.

When a human changes the saved text or kind/confidence metadata of an AI-authored note, the note and reader keep
the original AI attribution and add **edited by human** beside it. The label is read
with the attribution for assistive technology. Opening and closing the editor or
saving identical text leaves it absent. It remains after repeat edits and a revert
because it reports edit history. Git-backed notes persist the marker through reload
and Git-to-Git transfer. External issue providers currently expose note editing as
unsupported, so they cannot create this state through Hot Sheet.

- **`feedback_needed` and `feedback_draft` notes render in the feedback-editor style in
  reader mode** (you can answer the ask / continue your draft). A new response starts
  empty; a saved draft is prefilled.
- **Explicitly editing an existing note is a different action from responding.** Direct
  editing is prefilled with that note's complete Markdown and autosaves the replacement
  by note id. A stored `feedback_needed` prompt—answered or not, sidebar, reader, or
  linked reader frame—is never opened for editing by a plain click or by typing a reply:
  every reply (typed, inline, or chosen) becomes its own new `regular` note and the prompt
  keeps its text (HS2-MB2Q10). Editing the prompt itself is a deliberate action
  (HS2-ZXGEFE): its header carries an **Edit Note** pencil (sidebar, reader, and linked
  frames), and a double-click on the prompt body in the sidebar does the same (the reader's
  single clicks stay inline-reply targets). Either opens the ordinary note editor in place
  of the response editor and hides Respond to Feedback; the edit autosaves on blur like any
  note and keeps the note a `feedback_needed` prompt marked as human-edited. A note edit
  survives a layout crossing (the reader redrawn as a pushed phone view, or back as the wide
  reader dialog): the redrawn edit takes focus and keeps its text, and the redraw is not a blur,
  so the edit stays open until the person leaves it (HS2-H9ZB5N). In a linked
  reader frame, Respond and No Response Needed both post to that frame's own ticket, never
  to the workspace selection (HS2-04XTV5). The server enforces the split too: a human text
  edit of an AI-authored `feedback_needed` note is refused with 409 Conflict unless the
  request carries `edit_feedback_prompt: true`, which the client sends only for a prompt
  the user opened with Edit Note.
- **Description feedback has no request note id** (HS2-M6ETWA). In the reader, Respond
  appends a regular note with the user's text. No Response Needed appends a regular
  "No response needed" note through the same qualified ticket route, without
  `response_to`. A stale dismissal whose description was resolved or replaced by
  another writer closes with an already-resolved notice and sends no retry. Note
  feedback still uses an exact request-note `response_to`; the server validates it.
  A `response_to` naming no request is refused with 400 and the typed code
  `invalid_response_target` (HS2-0HV47E). GitLab keeps an issue's `updated_at` across note
  changes, so a dismissal whose request was deleted there passes the token check. On that
  code a dismissal re-reads the ticket and closes with the same already-resolved notice. A
  typed reply to a missing request still shows the error.
- **Feedback prompts support user-chosen inline reply points.** In reader mode, the
  client maps a click in the rendered Markdown to the corresponding source-character
  boundary and inserts a focused reply field at that exact point. Enter/Space on the
  keyboard-accessible prompt adds a reply at the end of the focused segment. Each reply
  field has a remove action that deletes the field and rejoins its surrounding prompt
  segments. On submission, the complete prompt is emitted as
  Markdown blockquotes with non-empty replies interleaved at the selected points; an
  optional general response follows at the end. If the user only enters general
  feedback, the response remains plain Markdown without redundantly quoting the prompt.
  The optional catchall response starts at half the ordinary note-editor minimum height
  so it does not dominate the feedback prompt, while remaining vertically resizable.
  A compact, text-only secondary **No response needed** action appends that exact text
  as a regular note linked to that request and closes it without mutating or deleting the
  ask. It uses an outlined button rather than an ambiguous acknowledgement icon. Clients
  keep it in the same action row, height, and centerline as the adjacent Respond action,
  and render the exact acknowledgement as a subtle ordinary note rather than another
  warning surface.
  If another writer resolved the request while this editor stayed open (answered,
  removed, or corrected to a regular note), the stale-token retry sees the refreshed
  ticket, sends nothing, closes the editor, and says "This feedback request was already
  resolved, so no response was sent." A typed response keeps the server's refusal and
  its draft, including when its text is exactly "No response needed". Only the explicit
  dismissal action carries local dismissal intent; reply text never selects that behavior.
  If the current authoritative note state already resolves the request, explicit dismissal
  sends no write. Successful dismissal clears only its matching general reply editor as
  well as inline replies and choices; it never leaves the draft open as a Note body edit.
  A later reply owner, newly typed input, or another project remains untouched.
  A response append does not enter the existing-note edit rebase or merge interface.
  Its local project, qualified ticket, request, and reader/frame owner retain response
  purpose through authoritative refreshes and further typing/blur. Pending text survives
  unrelated reader renders; inline response edits keep its existing 150 ms coalesced
  publication, while a closed/reopened owner rejects obsolete input. Refusal never turns
  it into an autosaved edit of the request. A removed request shows the local draft as
  **Unsent response to removed request**, with its captured context and no dismissal
  control; Respond still sends the original `response_to` and can be refused. Closing,
  switching owners, or successful submission resets only that owner (HS2-VBFSZJ).
  Description Respond retains its existing regular-note append without `response_to`;
  the separate description dismissal limitation is tracked in HS2-M6ETWA.
- **Feedback prompts may offer explicit choices.** Every uppercase `CHOICE` or `CHOICE:`
  line followed by a Markdown list (blank lines may separate the header from the list and
  loose list items; a switch between bullet and numbered markers ends the list) becomes a
  labeled multi-select grid of Kerf `ContentItem` rows (`selectionMode="multiple"`,
  HS2-3XV34B). A note may hold several groups (HS2-83YCDP): prose between groups renders
  in order, `CHOICE` text inside fenced code is ignored, and each group is its own list
  labeled by the prose line preceding its header, or by the question written after the colon
  on the header line itself (`CHOICE: Which approach?`, optionally bold), which then renders as
  a visible paragraph above the options (HS2-3MHSBS); text after a colon-less `CHOICE` stays
  prose. A numbered `CHOICE 1: <question>` line (optionally bold) is also a group header with
  that inline question when a Markdown list or a lettered run in another marker style follows
  it, so `CHOICE 1:` … `CHOICE 6:` headers each with their own list form six groups; followed
  by anything else it stays a numbered lettered block (HS2-WX8BE6). The dashed form
  `CHOICE 1 — <question>` (em dash, en dash or hyphen) opens a group the same way, with one
  trailing colon dropped from the question; a list indented two or more columns past the line
  stays that block's details, a numbered group header starts its own group even when its number
  continues a preceding numbered run, and an empty `CHOICE` header directly before one yields to
  it (HS2-4RPP0G). **Multi-line choices and lettered blocks (HS2-EWF0FT).** A list item's first line is
  its label; its lazy continuation lines and lines indented to its content (indented
  paragraphs and nested lists, blank lines allowed) are its details, rendered under the label
  in a smaller Markdown size inside the same option. A run of paragraphs led by lettered choice
  headers also forms a group, with or without a `CHOICE` header above it: `CHOICE A: …`,
  `Option B — …` (letters, or numbers after the keyword), or a bare `C)` / `C.` lead, each
  optionally bold. The headers run A, B, C… (or 1, 2, 3…) in one marker style; without a
  `CHOICE` header at least two are required. The header text without its bold markers is the
  label; text after a bold lead that carries its own label (`**CHOICE A: Label.** details`),
  the rest of the paragraph, and any paragraphs before the next header are the details. After
  the last header only its own paragraph and indented paragraphs belong to it (or, when it is a
  bare header and an earlier block has details, the one following paragraph), so a trailing
  recommendation stays prose. A heading or `CHOICE` header ends a lettered run; quoted, inline
  code, fenced, and indented-code text never parses. The Rust model
  (`hotsheet_model::feedback_choices`) implements the same grammar, checked against one shared
  corpus, for server-side note checks. Selection modifiers act within one
  group and leave other groups' selections intact. A normal click selects one option or clears the sole selection; Command on
  macOS and Ctrl elsewhere toggles additional options, while Shift selects a range.
  Enter or Space on a focused option acts as a normal click, and arrow keys move between
  options. Zero or multiple selections are always valid. Selected options use Kerf's
  selected ContentItem presentation (`aria-selected`). Option content uses the same Markdown and attachment
  reference rendering as notes, including image references. Submission records the
  selected option labels (never their details) in the regular response note (a single group as
  `Selected choice(s):`; multiple groups as each answered group's bold question line
  followed by its selected bullets) and may include the existing
  freeform and inline responses; the choice list never makes an answer mandatory.
- **`regular` and `status` notes, and the ticket `details`, use the same direct editing
  affordances in the reader as they do in the inspector.** Rendered Markdown owns its
  own whitespace; note containers must not preserve the renderer's HTML formatting
  whitespace, which would create artificial blank lines between list items.
- **`activity` notes render in both Notes and the chronological Timeline** ordered by
  `created_at` (ULID tie-breaker). Notes retains the complete Markdown record with a
  quieter, unfilled, smaller Activity presentation so regular notes retain primary
  reading emphasis; Timeline is a compact index containing only the
  optional durable `summary` headline. It never repeats the full body or a subtitle.
  New AI-authored activity notes supply a plain-text, one-line, outcome-oriented
  `note_summary` in the same write. Legacy notes and providers without structured
  summary metadata use a Markdown-stripped, word-boundary-truncated first-line fallback;
  clients never invoke AI while rendering or opening a ticket. A completion confidence
  score (HS2-DWTJ43) is appended to the headline of the first Completed/Verified
  transition in each completion cycle as `Completed · 82% confidence`, using that cycle's
  newest scored note (a reopen starts a new cycle), so historical completions keep the
  score they were completed with. Never collapse duplicate,
  repeated, or reversed transitions;
  each entry is historical context. Every actual status change appends one of these
  durable activity notes. For tickets created before transition recording, clients also
  show the lifecycle timestamps the ticket still carries (`created_at`, `completed_at`,
  and `verified_at`) so the timeline is never blank. Show `edited_at` when it differs
  from creation. Render status-transition entries as the concise destination label
  as past-tense actions (`Started`, `Completed`, `Moved to backlog`, `Moved out of
backlog`, `Re-enqueued`) while retaining the full durable note text and using the
  source state where it changes the action's meaning.
  Show elapsed time along the connector between successive entries, with seconds for
  gaps under three minutes, minutes under three hours, hours under three days, and days
  thereafter. Place each label at the center of its connector and join the number and unit
  without a space (for example, `98s` or `3m`). The final entry has no gap label.
  When the ticket's store holds AI usage events attributed to it (`docs/14` §14.2), each
  gap label also carries the tokens and models recorded between that entry and the next
  (`3m · 38K tokens · opus`; models by descending token share, at most two named, the rest
  counted), and the final entry carries the usage recorded since it (the phase still open).
  Every rail label (the entry times, the gap labels, and the final usage label) starts on the
  same time-column edge. The entry times use the entry titles' color, size, and weight, which
  sets them apart from the quiet gap labels. Under the rail, a compact value table breaks the
  ticket's usage down by model, in descending token share (`opus — 176K tokens · ≈$1.52`),
  then a `Total` row (`214K tokens · ≈$1.84`).
  Events older than the first entry count toward the first gap; a gap with no events has no
  usage label. The total's cost appears only when every live event is priced, adding the
  settled rollup's per-ticket cost once raw events have been pruned. A model's cost appears
  only when all of its live events are priced and no settled rollup cost exists, since the
  rollup keeps no per-model split. The client reads
  `GET /checkouts/{checkout}/tickets/{ticket}/usage` when a ticket is selected or when its Timeline
  opens in the inspector or workspace reader. A failed read keeps the last known usage
  (HS2-ZA7W6E, HS2-J14225, HS2-NQ1W4Q).
  While someone holds a live claim on a Started ticket, the final entry is the stage under way:
  a spinner replaces its rail dot and its gap label shows the time left, this project's median
  duration of the current phase minus the time already in it (`~12m left`, `Soon` once overrun;
  the title names the typical duration). Without phase history it shows the claim's ETA, and
  with neither only the spinner. The checkout ticket detail supplies
  `checkout_phase_estimate_ms` from indexed project history across linked Git stores.
  Each eligible completed ticket contributes its total time in the phase, including repeated
  visits. The timeline displays the estimate from that detail response
  (HS2-ST6RN1, HS2-9AP3M3).
  Beside each step title a thin bar shows that step's slice of the ticket's total time, placed
  after the earlier steps' slices on a neutral track. A closed ticket uses its actual total and
  its final step has no bar; an open ticket's last step runs until now, and while it is actively
  worked the stage's remaining estimate follows in a lighter fill and joins an estimated total.
  Each bar is named and titled with its share, for example `18% of the total time` (HS2-TE86WX).
  Usage appears after a driven or supported terminal turn reports token telemetry while
  its session holds exactly one live claim on this ticket. Local Codex Work sessions
  outside those surfaces capture numeric usage when a CLI or MCP claim is released,
  using the exact session-worker binding and claim interval (HS2-2K2D7E). The timeline
  fetches that captured usage when the ticket is selected. Unclaimed work remains in
  project metrics; earlier unattributed raw events cannot safely be assigned afterward.
  Started-phase changes appear as concise Timeline entries (`Analyzing`,
  `Planning`, and so on). Their generated activity notes are omitted from the
  Notes list, while other activity notes remain visible there.
  Rich native tool events and distilled background/subtask milestones remain tracked by
  HS2-SW655F and HS2-3GRNZW respectively.

**Project statistics (HS2-Q1WCCY).** Opening a project's statistics (the sidebar
completion summary) shows its completion-confidence calibration:

- **Navigation (HS2-JK3DXP):** the current project tab stays selected, the sidebar completion
  summary is pressed, and the Cross-Project Stats switch stays unpressed. Selecting another
  project keeps Stats open and shows that project's report; selecting the current project tab
  returns to its last list or column ticket view. Selecting a sidebar ticket view also returns
  to that workspace. Opening a different project's summary from the Workspace Grid selects
  that project tab with its report. Cross-Project Stats remains a separate switch.

- **Scrolling:** the center statistics Pane owns vertical scrolling within the work area,
  so long reports remain reachable while the project strip and side rails stay in place.
  The outer ticket workspace does not scroll this Pane (HS2-DX3EWW).
- **Per-band table:** completions, verified, reopened, pending, a reopen-rate bar (shown once
  a band has a resolved completion), and the mean score.
- **Recent completions:** up to eight, each with its score pill and outcome.
- **States:** loading, error, and empty states use Kerf `EmptyState` / `StateBanner`.
- **Freshness:** the report reloads when the project's change stream reports ticket
  changes while the view is open. It never polls.
- **Narrow widths:** the table scrolls inside its own container.

**Phase durations (HS2-QYXMM7).** Below the calibration, the statistics view shows the
checkout's phase report (`GET /checkouts/{id}/phase-report`, HS2-8N7QZ2):

- **Table:** one row per started phase that any ticket in the range recorded, in workflow
  order. Each row gives the number of tickets and the median, p75 and p90 of their wall time
  and their active time (only while a worker held the claim). Durations use the CLI's
  compact form (`45s`, `12.5m`, `3.2h`). A summary names the completed tickets and how many
  have phase history.
- **Range:** From and To date fields (Kerf `TextField`) are inclusive UTC days, sent as
  `since` and the day after To as `until`. A blank field is open-ended. A change applies
  at once, with no Save. The range is kept per project while the app runs.
- **Freshness:** the report loads when Statistics opens, when the range changes, and when
  the project's change stream reports ticket changes; it never polls. A reload of the same
  range keeps the last table visible; a new range shows loading.
- **States:** loading, error (including a refused bound) and empty ("No Phase History") use
  Kerf `EmptyState` / `StateBanner`, with the range fields still shown.
- **Narrow widths:** the table scrolls inside its own container.

**Ticket flow and usage (HS2-38RJMK).** Project Stats and Cross-Project Stats show
current ticket totals, 14 days of completed-ticket throughput, current status and
category distributions, average completed-ticket cycle time, recorded cost and
token totals, and cost by model. The cross-project total counts a Git ticket store
linked to several projects once; project rows retain their individual view. The
dashboard loads checkout-scoped analytics on open and refreshes from the existing
project change stream. Loading, failed, empty, and unsupported provider sources
remain explicit. Historical cumulative flow is labeled unavailable pending durable
transition history (HS2-XKXE7V).

**Repository size (HS2-QF44T7).** Below the calibration, the statistics view shows a
"Repository size" section built from `GET /checkouts/{id}/repository/size` (see
[04](04-core-server-cli.md) "Headless platform APIs"):

- **Entries:** one per repository: the code repository first, then each ticket source. Each
  has a heading (`Code repository: <alias>` or `Ticket store: <name>`) and a Kerf
  `ValueTable` with these rows:
  - **Status:** a `Badge` showing the level (Within limits, Over soft limit, Over hard
    limit) or why the entry was not measured.
  - **Git objects:** the size and object count.
  - **Attachments:** for stores, the size and file count; prefixed with "At least" when the
    server's bounded walk was truncated.
  - **Location:** the path, middle-truncated with the full path as a tooltip.

  A store inside the code repository says it shares that repository's objects.

- **Limits:** a warning `StateBanner` names each repository over GitHub's 5 GB soft limit. A
  danger `StateBanner` with alert urgency names each one over the 10 GB hard limit. The
  server computes the level; the client never recomputes it.
- **States:** loading, error, and "Nothing to Measure" use Kerf `EmptyState` /
  `StateBanner`. Sizes use decimal units (`5 GB`), matching GitHub and the CLI.
- **Freshness:** measured once each time the statistics view opens; it never polls.
- **Attachment compaction (HS2-RFJ1GN):** a dedicated Git ticket store can preview every
  old duplicate, oversized, or orphaned payload candidate. The operator enters a new
  mirror backup path and the exact `rewrite <branch> <fingerprint>` confirmation. During
  execution, the form shows a pending state; errors stay beside it. Success shows the
  pushed head, backup location, size change, and collaborator recovery steps. The CLI
  remains available for headless operation.
- **Project shell warning (HS2-P1GYWH):** the client also requests the report once when a
  project is first shown in a session. While the report's level is `warning` or `critical`,
  the project shell shows `RepositorySizeBanner`, a warning-toned `ShellBanner` naming the
  repositories at that level and GitHub's soft or hard limit. It has two actions:
  - **View Repository Size** opens that project's statistics view.
  - **Dismiss** hides the strip at that level for this open. A later report at a higher
    level, such as from the statistics view's refresh, shows it again.

  The banner reuses the server-computed level and the statistics view's per-project report,
  so it adds no timer and no request beyond the one per project.
  Repository size changes with commits, not ticket events, so ticket change-stream events do
  not reload it. The one exception is a `repository_size` change event for this checkout,
  which the server publishes when its background sync raises a ticket store across a limit
  (HS2-KKFEY5). It reloads that project's report, so the banner appears without polling.

- **Ticket-store publication failures (HS2-ADHFKZ):** the client requests
  `GET /checkouts/{id}/repository/sync` once when a project is first shown, and again only
  on a `ticket_store_sync` change event for that checkout. A failed request keeps the last
  report. A request that gets no answer, a 5xx, 408 or 429 is asked again on the client's
  bounded backoff (1 s doubling, at most five tries in a row); one that keeps failing, or
  any other refusal, is forgotten so showing the project again asks again (HS2-JGFPG4). It
  raises no toast (HS2-JAJFC2): an unreachable server is already shown by the app's
  connection state, and a refusal means there is no health to show. The project shell shows `TicketStoreSyncBanner`, a warning-toned `ShellBanner`,
  while any linked Git ticket store is `rejected`, `conflict`, `rebase_in_progress`, or
  `history_recovery_required`, or has been `offline` or `blocked` (a Git lock file,
  HS2-6ACT5Y) for three or more passes. A `push_raced` store (another machine published
  first during every push attempt, HS2-R2BC3N) shows no banner: the server retries it
  within seconds. A `blocked` store's sentence is the server's
  reason, which names the lock file and its age. A
  `conflict` or `rebase_in_progress` that Hot Sheet is still repairing (an AI ask
  `started` or `session_asked`, under 30 minutes old) shows no banner (HS2-D4TK0W). While every
  store publishes but one holds `stranded_saved_writes` (ticket changes an interrupted recovery set
  aside and never wrote back, HS2-RDPT34), the same strip says how many ticket changes in that store
  were never restored, that they are kept only in a Hot Sheet backup, and repeats the server's next
  step naming `hotsheet-cli sync --restore-saved-writes <ref>`; a failing store's next step already
  names that restore (HS2-1HRYD9). The banner for a failing store:
  - names the store, or the number of failing stores;
  - says why in one sentence, naming an oversized unpublished file and its size;
  - says that tickets are saved on this computer and how many local changes are
    unpublished;
  - repeats the server's next step, which names the headless `hotsheet-cli` command, as
    plain text: the server's Markdown code-span backticks are dropped (HS2-GN2S3F);
  - while an AI was asked to repair the stall (`ai_help`, HS2-QR1K8R), says whom Hot Sheet
    asked and how it went, once: when the server's next step already says so (an ask in
    progress or an ended session) the strip does not repeat it, and a failed ask keeps its
    own sentence. An `Open <slug>` compact pill button, StateBanner's action, opens the
    repair ticket through the shared `open-linked-ticket` action (HS2-GEF1AS).

  It has no dismiss and clears when a sync publishes again. The state contract is
  [02](02-ticket-storage.md) §2.12.2.

  **Keep general sync recovery explicit (HS2-4VPTR5).** The strip presents the
  server's headless next step for restoring saved writes, aborting a stalled
  rebase or merge, and adopting a resolved history. The person runs the chosen
  command against the named store. Restore applies a selected backup ref, abort
  ends the current replay, and adopt selects a resolved commit. The command
  checks the current store state before acting, including when the strip is
  displaying an earlier report. The [guided oversized attachment repair](02-ticket-storage.md#2122-sync-health-publication-failures-and-recovery)
  has its own preview, backup and confirmation workflow (HS2-VYPTN0).

- **Group registry publication failures (HS2-VFYSQK):** the group-list read the client
  already makes (on project load, after each group operation, and on a
  `group_registry_sync` change event for the shown project, HS2-1CWD0H) carries
  `registry_sync`. While it is `blocked` or `failed`, the shell shows
  `GroupRegistrySyncBanner`, a warning-toned `ShellBanner` directly after
  `TicketStoreSyncBanner`, with the server's one-line detail and a sentence saying other
  clones do not see new or renamed groups yet. It adds no timer, has no dismiss, and
  clears on the next read that reports another state, so it follows the server's
  background commit and sync-loop recoveries without a group operation. Only the newest
  read for a project is kept ([35](35-ticket-groups.md) §35.7).

- **Narrow widths:** value tables stack under their labels.
- **Load start:** opening the view starts both reports outside the opening effect's
  dependency tracking. Previously, starting a request synchronously inside the effect made
  the effect depend on the server-busy counter. Every response then re-ran the effect, and
  both reports reloaded in a tight loop. The server-busy counter now reads its own state
  untracked, so no effect that starts a request can subscribe to it.

Note authorship comes from the note's recorded `actor` (HS2-32QDZ3):

- **AI notes with authored text** use the shared label "AI-generated by <tool>". The tool is
  named from the worker id's leading segment (Claude, Codex, OpenCode, ...); an opaque id
  falls back to "AI" and is never echoed. Plain status events and automatic status-change
  activity show the author without the generated-content label or error warning. An activity
  entry that also contains authored prose keeps the label. The recorded actor is retained
  in every case (HS2-T1BKCZ).
- **Human notes** show the recorded id, or "Human" when none was recorded. The web client
  marks its own updates, closes, and batches as human (HS2-XF81CJ).
- **System or unrecorded notes** show "Hot Sheet".

Ticket summaries distinguish AI-created tickets (HS2-9FPHWY). The shared `TicketRow` reads the
ticket's recorded `created_by` through `aiCreatorLabel` (`src/ticket-creator.ts`), so list rows
and column cards, at every width, follow one rule:

- **AI-created** (`created_by.role` is `ai`): the title renders as plain text instead of
  `<strong>`, the same regular-or-strong choice Kerf `Text` exposes as `weight`. A light gray
  Lucide `bot` glyph leads the tags list and wraps with it. It has the accessible name and
  tooltip "Created by AI", plus the tool when the creator id names one, for example "Created by
  AI (Claude)". An ordinary unselected AI row uses a half-transparent surface in both list
  and column presentations; selected or specially colored rows keep their normal surface,
  and text and icons remain opaque (HS2-1NBJZH).
- **Human, Hot Sheet, or unknown creators** keep the prominent bold title and no glyph. Tickets
  created before the field existed, by unspecified callers, or in external trackers have no
  recorded creator, so they are never shown as AI-created.
- **AI for a person** (`created_by.on_behalf_of` is `human`, HS2-BZQ5V6): an AI created the
  ticket because a person asked for it, in chat or through intake of their own request. The
  summary renders exactly like a person's ticket: bold title, no glyph, opaque surface, and
  `is:ai-created` leaves it out. The authorship stays honest where creation is shown as text:
  the inspector Timeline's creation entry reads "Created by AI (Claude) for you" (the tool
  from the creator id, or "Created by AI for you") instead of "Ticket created".
- **This client** marks the tickets it creates as human.

AI-authored notes, narration items, and activity summaries use the shared `AIContentLabel`;
attribution is persistent rather than hover-only and is repeated in the containing artifact's
accessible name. In the conversation transcript, the side and color of each bubble identify
the speaker, so assistant turns omit the repeated visible attribution while retaining an
accessible name with the tool and their feedback controls (HS2-WV9TWE).
Narration and distilled summaries explicitly say that they may contain
errors. Thumbs feedback appears only when the composition has a selected ticket whose
provider supports structured AI feedback. The optional explanation and consequence-oriented rating are
stored on an ordinary ticket note. Choosing a thumb opens an app dialog with an optional
multiline Markdown explanation; Cancel or dismiss leaves the rating unchanged (HS2-JS82BZ).
A repeated rating from the same browser and target
corrects that note; clicking the same thumb again offers withdrawal. The browser keeps
a random rater id locally, and the note records it as human authorship without showing
the opaque id in the card. The rating remains syncable and auditable. Git-backed
providers accept the structured write; other providers report an explicit unsupported
error. Legacy notes without durable AI provenance are not
guessed from their prose or author-like display text.
Feedback notes nested below an AI note stay behind a small quiet disclosure with a
chevron beside its label. Expanded feedback starts without a separator, and its
notes use a flat surface without an extra border or inset (HS2-2V52Z6).

**Live claim in the inspector and reader (HS2-QKNQXC).** While a ticket has a live,
non-expired claim lease, the inspector and reader header leads its status notices with a
brand-tinted "<holder> is working on this" line: the holder's worker label (else worker id), the
shared activity slot, and, when the claim carries an ETA, the same progress ring and time
left (or `Soon` once overrun) that list and column rows show (HS2-XQMDQB). It uses the rows'
local ETA clock, so the countdown never triggers network requests, and it disappears as soon as
the claim is released, expires, or the ticket reaches a terminal status. The spinner and ETA ring
come from one set of shared components (`components/active-claim-indicator.tsx`,
`active-claim-spinner.tsx` and `claim-eta.tsx`, composed by `active-claim.tsx`'s `LiveClaimNotice`)
so rows and headers cannot drift.
The inspector and reader compose the holder and ETA as a Kerf `StateBanner` with a
public-token-colored `LoadingSpinner` when progress is indeterminate (HS2-Y913AE); the same-sized ETA ring
occupies its icon slot while the estimate is on track (HS2-SNC0S3/1FYDF0). The time-left
label stays in the banner action, and the claim label remains accessible (HS2-KEHG7H).
The time-left label has an inline gap from the holder text. Generated worker ids show a
short tool name (for example, Codex) in the banner, and other long names are shortened;
the full worker id stays in the banner tooltip and activity indicator's accessible name
(HS2-CR3GNJ).

**AI completion confidence (HS2-DWTJ43).** A note carrying a `confidence` score renders a
compact Lucide `gauge` badge with the percentage in its header beside the timestamp,
tinted by rubric band through Web Awesome tokens (90-100 success, 70-89 brand, 40-69
warning, below 40 danger) and named "Confidence NN percent" for assistive technology.
Every scored note keeps its badge, so earlier completions remain visible as history.
List rows and board cards show the same compact pill (gauge icon + percentage, band
tint) beside their other pills for a completed or verified ticket. The pill reads the
list row's `latest_confidence`, so low-confidence completions stand out while browsing
(HS2-A0Q6G6). A
`completed`/`verified` ticket with a server-derived `latest_confidence` shows a labeled
"Confidence NN%" badge plus "Reported by the completing AI" in the inspector and reader
header, beside the other header status banners; it disappears as soon as the ticket is
reopened, and re-completing without a new score does not bring the old one back. Clients
display the server's derivation rather than re-deriving it, and copy/paste carries a
note's score with the note. Editing a note's text in the client keeps its score (the
client never sends `note_confidence` on a text edit). The score is the completing AI's
self-report, so the web client deliberately offers **no human control** to set, correct,
or clear it (HS2-CY4CWC); agents and authors correct a mistyped score through CLI
`--edit-note --note-confidence`/`--clear-note-confidence`, the server `note_id` +
`note_confidence` PATCH, or MCP `hotsheet_update`, and the card badge and header follow
the next ticket read.

**Feedback needed is needs review.** These are one user-facing concept, not competing
ticket states. A `feedback_needed` note, a description containing the case-sensitive
`FEEDBACK NEEDED` marker, and an explicit review request all project to
the same "Needs review" badge and purple leading rail in list and column presentations.
The shared inline search field accepts `is:needs-review` in the workspace toolbar,
ticket rail, and saved-view query dialog. It matches that same normalized state,
including review requests and unanswered feedback; a response removes a feedback-only
ticket from the results. Boolean expressions, view scope, and All Tickets scope retain
the same meaning. A search without Boolean operators is one conjunction. Every
`is:` term the store can evaluate goes to the provider or index as one `is=` filter,
alongside `tag:`, `group:` and the other qualifiers. The search then reads one bounded
page and pages on demand like plain text, and the remaining words keep the server text
filter (HS2-VGPV7R). `is:active` compares claim leases with the server's read time
(HS2-M9F08J). A Boolean expression is sent whole as `expr=` and evaluated by every source
(HS2-27QCGC). The search then reads bounded pages like any other, and sidebar counts read
only matching pages. Each page counts as filtered only when it reports
`expression_applied`. Checkout expressions also accept `has:commit`, `due:`, and
`is:overdue` with checkout context (HS2-95HEEQ). When an older host refuses a term
or predates `expr`, the client reads again without it and evaluates all candidate pages.
`type:bug` (alias `category:`) filters by ticket category. It completes the built-in
categories plus any custom category on a loaded ticket, and composes with `is:` states
in the same indexed request (HS2-Q5RDD1).
`priority:default` filters by stored priority (`highest`, `high`, `default`, `low`, `lowest`;
`urgent` names `highest`). It completes those values and is sent as the indexed `priority=`
filter, or evaluated in a Boolean expression like `type:` (HS2-QZQQAD).
`milestone:`, `has:milestone`, `due:` and `is:overdue` follow docs/38 §38.6 (HS2-SV5CM3).
`branch:release/stable` finds tickets with linked commits reachable from that Git branch (HS2-6E0H3X).
`milestone:` completes titles from the checkout's milestone listing. The index takes
`milestone`, `has_milestone` and inclusive `due_before` filters. Boolean expressions
evaluate due bounds and `is:overdue` in the checkout. Without Boolean operators,
the client evaluates day-count and lower due bounds and `is:overdue` locally against
the effective due date in the project time zone.
Search help lists them under Milestones.
Use `is:waiting-on-you` for the Live sidebar's narrower set of Started tickets
with unanswered feedback in the project's hosted Git stores (HS2-15TCAN).
Combined searches use that same source membership for the term.
The sidebar inspector uses the "Needs review" banner without adding a redundant full-height
purple rail; the modal reader retains the rail and banner. The underlying note still carries
the specific question and feedback editor. The unified needs-review row/reader rail
takes precedence over blocked and Up Next rails so the outstanding decision is never
hidden. The server's compact row exposes the source `feedback_needed` boolean and
the normalized `needs_review` boolean (including review requests), so the client
can present either state without loading full ticket notes.
In the sidebar inspector, each pending feedback note or marked description has a full-width
**Respond to Feedback** action directly below its body. It is omitted from answered asks
and from reader mode itself. Activating it opens reader mode on Info,
scrolls the active source into view, and focuses its response editor. A pending feedback note
whose prompt holds `CHOICE` groups shows them in the sidebar as the same selectable lists as the
reader (the production `FeedbackPrompt`, HS2-08EAH1), stacked full width so they wrap in the
narrow rail. Its prose stays plain Markdown there (inline replies are written in the reader, and a
double-click on the prose still opens Edit Note, while a double-click on an option only toggles
it). Sidebar and reader share one selection state, so Respond to Feedback opens the reader with the
sidebar's choices already selected and the reader's Respond posts the same response. A marked
description whose prompt holds `CHOICE` groups shows them in the sidebar the same way, under the
same shared selection (HS2-0MET3B). Its Details surface keeps click-to-edit: a click, double-click,
or Enter on the prose opens the description editor, while a click or Space on an option only
toggles it. Because the surface then holds the option lists, it is a labelled group rather than a
button. Reader descriptions
reuse the same Markdown choice selection, inline reply, optional general response, and
No response needed controls as feedback notes; submitting adds a regular response note.
Large reader text applies to active feedback prompts and choices as well as ordinary,
activity, and status notes, including their Markdown paragraphs, lists, code, and headings.
An active feedback description uses the same warning border/fill and content insets as a
feedback note in both inspector and reader. Reader mode also gives it the standard
circle-alert icon and "Feedback needed" heading so its meaning is explicit in context.
For newly written note-driven feedback, every `feedback_needed` note remains open until
a regular response or `No response needed` acknowledgement names that request note in
`response_to`. Unrelated regular notes and later requests leave it open. Needs review
remains active while any request is open; each answered ask uses ordinary note
presentation. Older notes without linkage retain the sequential rule: the most recent
regular or `feedback_needed` note controls state. Activity/status notes remain neutral.
The reader's reply to a feedback request is a draft for a new note. Background ticket
refresh preserves that reply without comparing it to the request note or showing a note
edit conflict; actual edits to existing notes still reconcile against their source text.
When a description opens the exchange, activity/status notes remain neutral and the first
regular note answers it. A later first-class feedback request supersedes the description.
The description marker decides only while no note takes part in a feedback exchange: once
any typed or legacy request, reply, or ordinary regular note exists (AI thumbs ratings
excepted), the notes alone decide. Answering a typed request therefore also settles a
description that merely points at it ("FEEDBACK NEEDED is on this ticket."), and the
description card shows the Feedback needed treatment and its No response needed control
only while the description itself is the open request (HS2-NVD36W). The core, the
provider-neutral projection for GitHub, GitLab and Jira tickets, and the client apply the
same rule. A description opens a request only from a line that begins with the marker;
a description that mentions it mid-line, in inline code, a quote or a code block never
shows Feedback needed or Needs review (HS2-FF9ZMS, docs/17).
An explicitly `regular` note keeps its kind even when its text carries an unquoted
`FEEDBACK NEEDED` line, so it opens no request. The note is still written, but CLI
(stderr), MCP `hotsheet_update`, and the server ticket and provider PATCH routes return a
warning naming `note_kind feedback_needed` as the fix, after an append and after an edit
that leaves such a note; linked replies are exempt (HS2-C1CFSH).
The same surfaces warn about an AI note that asks the maintainer a question (a `CHOICE`
group, or a `FEEDBACK NEEDED` label in a heading, emphasis or before a colon) while its
kind resolves to Regular, and about an AI feedback request that cites a note id instead of
restating its questions. The note is written unchanged and never reclassified (HS2-4ZC8VT,
docs/17).
For compatibility with HS1 and early HS2 automation, a regular note whose kind was not
set explicitly is normalized to the `feedback_needed` kind at the wire boundary, and
participates in the same exchange, when a line begins with the case-sensitive all-caps
phrase `FEEDBACK NEEDED`. Notes use the description rule (HS2-RG6Z9H, docs/17): context
may precede it on earlier lines, HS1's `IMMEDIATE` prefix is accepted, and the colon is
optional; a mid-line mention, inline code, a code block and lowercase prose do not match,
so a note that only discusses the marker stays an ordinary note.
The marker is ignored inside Markdown blockquote lines (those beginning with `>`), so a
reply that quotes the original request back — which the inline-reply composer produces —
is not mistaken for a new request and does not reopen the exchange (HS2-HG7FZ0); an
unquoted line-start marker the author adds in the same reply still opens one.
New core writes promote the same marker to the first-class kind. Rebuilding an older
disposable index must therefore recompute the compact flag for unchanged ticket files.

**Reader mode is a directly editable focus surface.** Opening reader mode shows the
ticket's details + notes on one large scrollable surface with no separate top-level edit
mode. The reader uses the available browser height with exactly 24px of backdrop above
and below; it has no desktop-height cap that leaves unnecessary vertical space. The Web
Awesome dialog owns the overlay geometry; a mounted but closed reader host has no fixed
viewport box, so ordinary ticket selection cannot paint an inert reader surface over the
workspace. Details
and ordinary notes expose their normal edit interactions immediately.
The workspace reader remains the editable surface for its selected ticket. Ticket links
open read-only reader layers above it (or above the sidebar inspector) so each frame can
hold an exact project-qualified ticket without sharing the workspace's edit drafts or
selection. Linked readers use the same responsive inspector composition; their compact
project/depth header remains visible at wide and narrow widths while covered frames are
inert and hidden from the active accessibility tree.
Its **A Large Small** action toggles a user-global preference that renders every
Details and note-content size from its own ordinary semantic size, including paragraphs,
lists, headings, quotations, code, tables, activity text, and edit fields, at exactly 1.5×.
Its enabled state uses the shared pressed-toolbar treatment around the icon. It does not
enlarge the ticket title, tabs, note metadata, or other reader chrome. The preference is
remembered when the reader closes and applies the next time any ticket opens.
The sidebar inspector and reader each own and persist their selected tab for the project.
Changing one surface's tab never changes the other; reopening or restoring the project
returns each surface to its own last selection. Feedback-response entry intentionally
opens the reader's Info tab without disturbing the sidebar selection. The Info, Timeline,
Code Review, and Attachments panels use Kerf's controlled `TabBar`/`TabBarItem` composition in
the sidebar, reader, and terminal ticket rail. Exactly one tab is selected and keyboard
focusable; Arrow, Home, and End keys move focus and activate the corresponding panel, while
narrow inspectors retain the same accessible tab names when their visible labels collapse
to icons. Attachments keeps its visible and accessible count badge.
Leaving the details editor performs its one server save (typing itself only updates the draft
and its local recovery copy) and returns that surface to
preview. When a pointer action outside the editor causes that blur, the save begins
immediately but the editor remains mounted until the originating click has reached its
target; Add note, tab changes, and other controls therefore act on the first click.
Closing the reader performs the same save-and-exit transition, so its shared
editing state never leaks into the sidebar inspector; stale save completions cannot close
a newer editor generation or a different selected ticket.
While editing details/notes **in the detail panel**, the **reader button stays
available**; clicking it **launches directly into the larger reader/editing mode**,
carrying the in-progress edit — so you can escalate from the tight inline editor to
the roomy one without losing your place.

Net: one consistent reader mode, kind-driven rendering, and a smooth path from the
constrained detail-panel editor to a spacious full-surface editor.

## 6.9 Mutation feedback and reconciliation

Local ticket mutations project their renderable fields into the current list and
inspector immediately, then reconcile from the authoritative PATCH response. A
single-ticket mutation must not synchronously reload the ticket collection, selected
ticket, or repository status. Responses carry a per-ticket generation: late responses
are ignored. Single-ticket reads, mutations, attachment operations, and code review
use the ticket's qualified `connection:native` identifier, so linked external sources route directly without probing every source
(HS2-HX0VM9). The current failed request restores its captured projection and
shows the error. The client emits `hotsheet:mutation-timing` with optimistic projection,
request, and single-ticket sequencer queue-wait durations for local profiling. Bulk
events include their ticket count and measure projection and the complete request sequence
(HS2-ZHN7XS).

Bulk mutations hold event-driven collection refreshes until their authoritative atomic
batch or best-effort request sequence settles. Their optimistic rows therefore cannot
disappear, reappear from an intermediate refresh, and disappear again while a multi-ticket
status move is in flight. Back-to-back bulk actions for the same project also run in the
order requested: each action derives its patch, inverse, and expected concurrency tokens
only after the preceding action has committed or rolled back. A successful second action
therefore uses the first response's fresh token, while a genuine external conflict still
restores that action's captured rows, reports the error, and does not poison later queued
work. Each queued action retains its owning project and applies optimistic, authoritative,
rollback, and undo state to that project's cached projection even if the user switches tabs
before it starts or settles; another selected project never cancels the requested mutation or
receives its error state. Attaching a ticket source, including after HS1 import, refreshes provider descriptors
before exposing the imported tickets for mutation.

Ticket creation follows the same immediate-authority rule: as soon as the create
response returns, the new ticket is inserted, selected, and opened for Details editing.
Attachment uploads continue afterward and update the selected ticket in place. Creation
does not block presentation on a collection, selected-ticket, or repository refresh.
A long-poll event caused by that same creation waits behind the local projection and its
ticket motion before performing one authoritative reconciliation, so it cannot replace
the collection while existing rows make room or while the new row fades in.

CI protects the deterministic contract (one PATCH and no follow-up collection/status
GET) and the projection/reconciliation logic. `npm run test:performance` is the stricter
local browser gate: after warm application startup, its click-to-next-frame projection
must remain below 100 ms; 33 ms is the aspirational two-frame target. Network/disk/git
completion is reported separately and does not delay acknowledged visual feedback. The
same warm 100 ms ceiling applies from the parsed authoritative new-ticket response to
its first DOM projection. The parallel suite asserts projection within the first animation
frame opportunity; the performance command runs one worker and additionally enforces the
100 ms ceiling, keeping machine contention separate from application scheduling. The
creation regression deliberately delays the request and reports transport separately,
so network or fixture latency cannot be mistaken for rendering work (HS2-126KNQ).
The mixed-project browser CPU baseline and worker boundary analysis are in
[22-ui-responsiveness-profile.md](22-ui-responsiveness-profile.md).

## 6.10 Repository status browser

The project sidebar repository summary opens a viewport-bounded master/detail dialog.
It is a list-detail layout built from Kerf's `recipe-list-detail-dialog` (HS2-3B8345): a
`SplitView` whose list `Pane` has its own quiet "Repository" toolbar title and whose detail
`Pane` header carries the dialog's icon, extra-large "Repository Status" title, state summary,
and Compare and Refresh actions. Nothing spans both columns. The list column is at most 432px
and at most half of a narrow dialog. On compact device classes (a handset or portrait tablet)
the split becomes a `NavStack` drill-down: the list root's toolbar carries the title and
actions above a one-line state summary, choosing a view (or starting a comparison) pushes its
detail with a "Back to repository views" control, and back returns to the list. Setup,
loading, and error states keep a single headed column on every device.
When the selected project folder has not been initialized as a Git repository, the same
dialog presents a typed recovery state instead of a raw Git diagnostic. Its explicit
Initialize action runs `git init` only at that checkout root, leaves every existing file
untracked, and never stages, commits, or pushes. A second step can add an `origin` remote
or be skipped; it is idempotent for the same URL and refuses to replace an existing
origin. Both mutations require the server secret, resolve only a registered checkout,
and start repository monitoring after initialization succeeds.
The headless twin is `hotsheet-cli checkout repository-init [reference] [--remote <url>]
[--json]` (HS2-BHF2K5). It runs the same shared `hotsheet_ticketing::repository_setup`
workflow, with the same checkout resolution, idempotence and existing-origin refusal. When a
live server is registered, the CLI posts these same two routes, so that server starts
monitoring and tells open windows. With no server, it runs the workflow directly, and
monitoring starts when a server next opens the project. Creating the hosted repository
and the first commit and push stay with the user, so the text output prints exact
provider-neutral next steps. A refusal, invalid remote, or unknown checkout exits non-zero.
(`bootstrap --remote` configures the standalone ticket store's origin, not the code
checkout's.)
The browser's API-consumer workflow keeps initialization, remote entry validation,
refresh results, and paged detail state independent of form elements and rendering.
It discards late responses from an earlier project, permits a new project's request
while the old one is pending, and resets pagination when the selected project
changes. The browser adapter reads the remote field, observes the detail scroll
sentinel, checks popover visibility, and renders the current workflow state
(HS2-J4WR11). Git rules and the authoritative status remain server-owned.
The master column uses value cells for branch, upstream, ahead, and behind, followed by
counted Staged, Unstaged, Untracked, Conflicted, and Commits views. The detail column
scrolls independently. File views preserve porcelain-v2 change kinds (including rename
origins) as compact rounded Git-letter badges (`M`, `A`, `R`, `?`, and so on), and
middle-truncate long paths while keeping their beginning and filename-visible ending.
Every file row has a visible ellipsis. Single-click and keyboard activation select a row;
platform-additive and Shift range gestures build a multi-selection without opening a menu.
Only the ellipsis and right-click open the shared action menu. Its Show Diff action opens exact staged,
unstaged, or conflicted working-tree file diff in the configured difftool after fresh
server-side status validation (and is disabled where no meaningful diff exists). A batch
selection opens every selected file in one difftool launch (`git difftool --no-prompt
[--cached] -- <paths…>` over exactly those paths, validated together and never a
`--dir-diff` temporary copy, so the tool diffs the real working-tree files; HS2-J7HQ5E,
HS2-TRJ9P7) and copies relative or absolute paths as newline-delimited
text; Open and reveal are disabled because they are single-file operations. Double-click
remains a direct shortcut asking the host to open a currently reported file. The menu also
copies relative or absolute paths, opens the file, or reveals it with host-specific
Finder/File Explorer/file-manager wording. The server re-reads status and validates repository containment before any host
launch. At roomy viewport heights the dialog is exactly tall enough for the complete
master column; at constrained heights it caps to the viewport and scrolls that column.
At phone widths up to 600px, the change evidence dialog stacks the view navigation above
the detail pane (Repository Status drills down instead, as above). The view rows stay visible first, while
repository metadata remains reachable by scrolling the navigation pane. The detail pane
keeps the comparison prompt, side selectors, and Open action usable at 390px (HS2-B2MD8Z).
An open Change Evidence popover follows its active ticket reader between the desktop
dialog and the phone stack, preserving the selected view. Escape dismisses the popover
before Back can leave the phone reader, and a later resize keeps dismissed evidence closed
(HS2-SQCBFK).
Value groups render each fact through the shared `ValueTableRow` contract, producing the
canonical bordered surface, aligned label/value columns, and inset row separators while
retaining a visible gap between repository identity and synchronization groups. Compare
and Refresh remain separate sibling toolbar groups with the toolbar's standard gap rather
than nesting inside one fused group (HS2-72Z7CB). Repository Status
column content is inset 8px below its toolbar and 16px at the sides and bottom, aligned with
the toolbar's leading edge. The change evidence master/detail
surface uses 24px roomy pane and viewport insets, 16px between homogeneous value groups
and for constrained pane insets, 8px inside empty/menu-row groups, and 4px for connected
path metadata and menu framing. Shared adjacent `ListItem` view rows remain gapless below
their 4px-separated `ListHeader`; fixed dialog, badge, row, and icon dimensions remain
explicit geometry (HS2-4Y6SM9). In `/ux-demo`, the example stack and repository-status
fixture can shrink with the catalog detail pane, so the embedded dialog plus its Compare
and Refresh header actions remain fully contained at both the 1280px catalog viewport and
the existing constrained layout. This catalog-only containment does not alter the
production popover's full-width or viewport-bounded geometry (HS2-MCHTAW).
The status snapshot contains counts and repository metadata rather than every detail
row. Each file view and the commit view request an initial 50-row cursor page, then an
intersection sentinel fetches further pages as the independently scrolling detail pane
approaches its end. The observer is rebound to the current rendered detail pane after
reactive updates, so replacing a view cannot strand a visible Load more sentinel. Server page sizes are capped at 100, and switching views or
explicitly refreshing resets the active cursor, so very large histories and working
trees do not create an unbounded response or DOM.

The Commits view embeds the same commit graph, configured difftool actions, and
multi-commit range presentation as ticket Code Review. Both individual commits and the
unpushed range are rediscovered and validated by the server immediately before launch;
arbitrary browser-supplied paths or revisions are rejected. Its Git Compare toolbar
action sits first in its own contained group, with Refresh last; it switches to Commits and toggles
a light-purple selection banner without a redundant Cancel action. While enabled, its
shared push-button appearance uses a darker semantic background, matching border, and
inverse icon so the mode remains visible independently of the banner. Compact A/B segmented
controls choose which side the next commit click sets and remain separated from Open;
selecting A advances to B, both
commits receive visible side labels, and Open remains disabled until two distinct sides
are selected. Open uses the same external-difftool affordance as a single commit. The
shared component's complete comparison state is represented in `/ux-demo`. Repository
status remains explicit-refresh/event driven and introduces no polling. The UX demo's
settings select switches among clean, dirty, ahead, behind, diverged, conflicted, and
error fixtures so every headline icon and subtitle can be reviewed deterministically.

Every server-provided multi-commit bundle is placed in history immediately above its
newest (`to`) commit, so the bundle action stays attached to the change it concludes
even when multiple disjoint ticket ranges are present.

## 6.11 Cross-references

- UX component inventory and `/ux-demo` contract: [ux-components.md](ux-components.md)
- Server-side PTY manager that hosts the arbiter: [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.4
- The server clients talk to + its auto-start lifecycle: [04-core-server-cli.md](04-core-server-cli.md) §4.3.1
- Remote/mTLS + mobile pairing: [08-distributed-and-remote.md](08-distributed-and-remote.md)
- Leased-claim pattern reused for size claims: [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.7
- Why clients don't embed the core / language rationale: [09-technology-decisions.md](09-technology-decisions.md) §9.2
- Feature areas a person turns on or off: §6.12

### Composition and stylesheet ownership (HS2-JMYRT3)

The [source CSS audit](CSS-OWNERSHIP-AUDIT.md) records every original stylesheet, ownership
rationale, remaining migration ticket, and exact upstream API blocker.

The client opts into Kerf's document baseline and marks its single mount container with
`kui-app-root` with `data-viewport="locked"`, Kerf's opt-in dynamic-viewport lock that clips
the document so only Panes scroll (HS2-4TN9GK). Application CSS owns only the
physical-to-logical safe-area bridge. Kerf owns document font metrics, surface, box sizing,
body margin, the viewport lock, and the definite height chain.

Startup, restoration, action-free messages, and inspector selection placeholders compose
`EmptyState` with a centered filling `List`. Connection feedback uses `StateBanner` and
`LoadingSpinner`; it carries no application animation stylesheet. Settings, notification,
and terminal operations navigation use `List` insets and dividers. Compact operation
summary headings and charts share the standard control gutter.

Notification queues use `List` for the same 12px spacing within and between pending/history
groups. Their page presentation uses standard control insets without an arbitrary width cap;
flush presentation adds no host inset. Empty queues use `EmptyState`.

### Changed Codex hook review notice (HS2-4AR09Z)

The local project-open bridge consumes the current CLI's structured setup report. When
Codex hooks change, the project carries `codexHooksChanged` with the project-relative hooks
path. `CodexHooksNoticeBanner` uses Kerf `List`/`StateBanner` to explain that setup succeeded
and instruct the user to run `/hooks` in Codex for this checkout. It has no application CSS.
The dismiss action clears that project's notice and leaves tickets available. Reopening
after a byte-identical refresh shows no notice; a later changed refresh shows it again.
A failed server/open step retains the undelivered notice across retries in the bridge
process; another checkout does not inherit it.
Setup failures use the separate **Project setup needs attention** warning, including
review instructions if a partial setup changed hooks. Failed opens retain that warning
until it can be delivered. See
[05](05-ai-tool-plugins.md) §5.7 for the shared CLI/server report and trust boundary.

### Codex instruction budget notice (HS2-XQPB6Q)

When the user's own `project_doc_max_bytes` in Codex's config is below the instruction bytes this
project needs ([05](05-ai-tool-plugins.md), HS2-TJQFNS), setup reports
`codex_instruction_budget_low`. The project-open bridge carries it as `codexInstructionBudgetLow`
(`path`, `value`, `needed`); a malformed notice is ignored.

- **Banner.** `CodexInstructionBudgetBanner` is a warning shell banner titled **Codex Cuts Off Project
  Instructions**. It names the value, its file and the bytes needed, and says to raise the value or
  remove it so Hot Sheet manages it. It sits after the Codex hooks banner and has no application CSS.
- **Dismiss.** Dismiss clears that project's notice for this open. The next open shows it again while the
  value is still too small, and not once it is large enough or removed.
- **Delivery.** Like the hooks notice, a failed server/open step keeps the undelivered notice for the
  retry.

### MCP launch notices (HS2-CATASJ)

When a tool's MCP config is shared with other servers, setup keeps only the portable
`hotsheet-mcp --project .` entry there, and a tool opened from the Dock or Finder may not start Hot
Sheet ([05](05-ai-tool-plugins.md), HS2-PN848F). Setup reports `shared_mcp_without_local_layer`
(`tool`, `path`) for a tool with no per-checkout local layer and `mcp_local_override_skipped`
(`tool`, `path`, `local_path`, `reason`) when it could not register Claude Code's local override.
The project-open bridge carries every complete one as `mcpLaunchNotices`; incomplete or unknown
notices are ignored.

- **Banner.** `McpLaunchNoticeBanner` is a warning shell banner per notice, titled **<Tool> May Not
  Start Hot Sheet Outside a Shell**, with the CLI's wording. The banners sit after the Codex
  instruction budget banner and have no application CSS.
- **Dismiss once per project.** Setup reports these conditions on every refresh, so Dismiss remembers
  that notice (its kind, tool and files, not its reason) for the project in this browser's local
  storage. Later opens hide it; a notice for another tool or file shows. Each banner dismisses only
  itself.
- **Delivery.** Like the other setup notices, a failed server/open step keeps the undelivered notices
  for the retry.

## 6.12 Feature areas: App Settings › Features (HS2-3GJZGG)

**Status: shipped.** A person can turn each non-core part of Hot Sheet on or off.

### Rules

- **One switch per area.** App Settings › Features is the last App Settings category. The maintainer chose one control per area, and Kerf `Switch` because each choice applies the moment it changes (HS2-1MSTXP carries the same change for the General pages).
  - **Experimental** areas are off by default. Each one's switch carries a short maturity line under its hint, rendered by Kerf as quiet italic `hintDetail` (KF-1N7QD5) and joined into the switch's accessible description (HS2-TC7GBH). The lines say how far along the area is and how lightly people have tested it; they never claim it is "functional". Optional areas carry none.
  - **Optional** areas are on by default, so a person can turn them off for a quieter workspace.
  - Core areas are never listed. The foot of the page names them in one line.
  - Restore Defaults clears every choice.
  - The app toast announces the latest switch or Restore Defaults result when its write settles
    (HS2-76HTJ0). The latest refusal stays inline. Each refused switch restores its last confirmed
    value unless a newer choice superseded that switch. A settings read failure appears inline
    separately and clears when the next authoritative snapshot arrives.
- **One machine-wide choice.** Each choice is a server setting, `features.<id>` in `${HOTSHEET_HOME}/settings.json`. It applies to every client of the host, phones included.
  - REST: `GET`/`PUT /feature-settings`. A PUT merges, and `null` clears a choice to its default. `POST /feature-settings/changed` announces a headless write.
  - CLI: `hotsheet-cli settings set features.<id> on|off|default` sets or clears a choice. Repeating it changes nothing. `settings get features.<id>` prints the effective `on` or `off`.
  - MCP: `hotsheet_feature_settings` gets defaults, configured choices, and effective values. Set one feature to `on`, `off`, or `default` to clear its override. Project and proxy modes use their server. Serverless mode writes its machine settings and notifies running hosts (HS2-VSCVZQ).
  - A headless feature write leaves checkout worklists and their ticket indexes untouched (HS2-3MKHVQ).
  - Every change pushes a cursored `feature_settings` change event. Clients re-read on that event and on each stream resync, never on a timer.
  - The desktop reads and saves this computer's choices (and Standby's) through an open local project's server, even while a remote tab is selected; a remote tab answers only when no local project is open. Remote tabs share the bridge's origin, so the client re-reads when that source changes, not when the URL origin does. Before this, opening on a remote tab showed the other machine's choices until a switch saved this computer's (HS2-N3QBVG).
- **New defaults reach everyone.** A choice that was never set takes the registered default. On upgrade, every install gets the new defaults with no migration and no notice.
  - For the beta the Workers view and the Announcer moved from Optional to Experimental and default off, because both are still rough (HS2-06BG7M). A machine that never chose now has both off. A stored explicit choice is never rewritten, so a person who turned either on keeps it on. A remembered Workers view is kept until the settings are read, so that person's reload does not drop it.
- **Turning an area off hides it.** Its buttons, view-switcher choices, menu items, shortcuts and settings controls go away.
  - A shortcut, a dashboard request or a restored view, tab or category for an area that is off is ignored. The client falls back to the project, the List view, the Info tab, the Ticket sources category or the Queue.
  - A statistics opener never stays clickable while its feature is off (HS2-CB0QBX). All projects belongs to Cross-project stats; any single project belongs to Project statistics. The completion charts and Workspace Grid gauge tiles become plain labeled summaries. The Workspace Grid triage rows become Kerf `ListItem` display rows: non-focusable named groups that keep their live state at full contrast, never dimmed disabled buttons (KF-0JPY4R, HS2-YJQWXX). The repository-size banner drops View Repository Size and keeps Dismiss. A stray click opens nothing and does not switch project tabs.
  - Its data is kept. Work that is already running continues: open AI chat tabs stay. An open chat keeps Save Conversation and its message menu's Copy and Download Message… actions, enabled; only the entry points that start or reopen a chat go away. `feature-gating.test.ts` and the providers spec pin this (HS2-JFGS52).
  - The CLI and MCP are unaffected.
- **The server consults two areas itself.** With Automatic ticket grouping off, the server spends no AI turn on new tickets. The per-project "Group new tickets automatically" setting keeps its value and its switch is hidden. With the Announcer off, the server decides announcer highlights by its rules and spends no AI turn scoring or wording them (HS2-G3HJZH, HS2-06BG7M).

### Registry

The list below is pinned in two places:

- the server, in `crates/hotsheet-ticketing/src/features.rs`;
- the client, in `clients/web/src/feature-areas.ts`, which adds labels and hints.

`feature-areas-policy.test.ts` (HS2-3GJZGG) checks both:

- The two lists name the same ids, groups and defaults.
- Every strip button, view-switcher choice, settings category, inspector tab and keyboard shortcut is either on its core list or tagged with a registered feature, through `data-feature="<id>"` or its kind's feature map.
- Every item of the ticket row menu, the note actions menu and the drawer's New Drawer Item menu is either on its core list or tagged `data-feature="<id>"` (HS2-0F8V45). Items in the note and drawer menus disappear with their feature off; the row menu's tagged items (Not Working…, the group entries, Automatic) are gated by the ticket view surface, and the test pins those gates.
- Every project sidebar section (the summary, Live, Host Stats, repository, views, commands, Drive and chat; Milestones left the sidebar for Settings in HS2-5528EM) is either core or gated by its feature, checked by rendering the sidebar with each feature off (HS2-0F8V45).

A new non-core entry point fails that test until it is registered.

### The areas

Experimental (off by default):

| Id                    | Area                      | What it hides                                                                                              |
| --------------------- | ------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `ai-chat`             | AI chat                   | The sidebar chat button, and the drawer's AI Chat and Saved Conversation… items                            |
| `drive`               | Drive with AI             | The Drive split button and its options menu                                                                |
| `project-stats`       | Project statistics        | Opening statistics from the completion chart, which stays but cannot be clicked, and from the grid sidebar |
| `cross-project-stats` | Cross-project stats       | The strip's Stats button, the All-Project Stats shortcut, and Show What Needs Me                           |
| `auto-grouping`       | Automatic ticket grouping | The row menu's Automatic group choice, the Project General checkbox, and the server's AI turn              |
| `note-repair`         | Note repair               | AI Fix This Note                                                                                           |
| `ai-recommendations`  | AI recommendations        | The guidance toolbar's AI Recommendations action                                                           |
| `code-review`         | Code review tab           | The inspector's Code Review tab                                                                            |
| `workers-view`        | Workers view              | The Workers choice in the view switcher and the overflow menu (HS2-06BG7M)                                 |
| `announcer`           | Announcer                 | The announcer control, reel and spoken narration, and the server's AI milestone turn (HS2-06BG7M)          |

Optional (on by default):

| Group     | Id                  | Area                          | What it hides                                                                                                                |
| --------- | ------------------- | ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| Workspace | `workspace-grid`    | Workspace Grid                | The strip's Grid button and its shortcut                                                                                     |
| Workspace | `commands`          | Commands                      | Sidebar command buttons and Project Settings › Commands                                                                      |
| Workspace | `repository-status` | Repository status             | The sidebar branch summary and its changes popover                                                                           |
| Workspace | `live-activity`     | Live activity                 | The sidebar Live section                                                                                                     |
| Tickets   | `ticket-groups`     | Ticket groups and saved views | Group sections and Group menus, Project Settings › Ticket groups, custom views and Add view. Grouped tickets show ungrouped. |
| Tickets   | `ticket-timeline`   | Ticket timeline               | The inspector's Timeline tab                                                                                                 |
| Tickets   | `confidence`        | Completion confidence         | Confidence badges, Correct Confidence, and the calibration table                                                             |
| Tickets   | `annotations`       | Attachment annotations        | Starting markup in the gallery, which also holds crop                                                                        |
| Tickets   | `not-working`       | Not Working reports           | The row menu's Not Working… action                                                                                           |
| Ambient   | `standby`           | Standby                       | The moon button, idle entry (and so the away digest), and the Standby settings                                               |

Always on: tickets, search, notes, notifications, permissions, the terminal drawer, ticket sources and accounts, trash, theme, keyboard, projects, settings, and the Systems screen (§6.13). Orchestration shows only for an Orchestration project, and HS1 migration only when an HS1 database is found, so neither is listed.

### Page layout

The page uses Kerf `List`, `Text` (h2/h3), `Switch` with hint, `Row` and `Button`, and no application CSS. Each list of switches takes the List's 8px left control inset. Each switch trails its row (`labelPlacement="start"`, HS2-MPWBX4), so the switch labels line up with the headings' text and the tracks sit at the row's end.

## 6.13 Systems screen (HS2-DR0ZSQ)

Systems shows the machines this app works with: this computer, and each paired remote server.
For each machine it shows what the machine is and its live readings. It is a whole-workspace
dashboard beside the Workspace Grid and Stats. The maintainer approved Design v1 Concept B
(machine detail, master-detail) and the Lucide `server` icon on HS2-DR0ZSQ.

### Entry point

- **Strip button:** a **Systems** button (Lucide `server`) in the project strip's Global
  Dashboards group, after Workspace Grid and before Cross-Project Stats. It is pressed while
  Systems shows.
- **Always present:** Systems is core and has no feature area (§6.12). The machine facts it shows
  came from the core orchestration inspector (HS2-JF3EA3).
- **Open in Systems:** the orchestration project inspector's Open in Systems action opens the
  screen with that project's machine selected (HS2-JF3EA3).

### Machines

The machine list is, in order:

1. **This Computer.** It is read through the first open local project tab.
2. **Each paired remote server**, in the order of the desktop's remote list. Each one is read
   through its first open remote tab. A paired remote without an open tab is read through the
   bridge's machine path for its binding (HS2-CMXKK2, docs/08). Opening one of its tabs moves the
   reads to that tab; closing it moves them back.
3. **Any other remote that an open remote tab reaches.** This covers a browser without the
   desktop's remote list.

A machine shows no readings, and says why, in three cases:

| Case                                                                               | What the screen says                                                                                                 |
| ---------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| A remote with no open tab, where the host offers no machine path (a plain browser) | **Not connected**, with "Open one of its projects in a tab"                                                          |
| A remote read without a tab that answered nothing (HS2-CMXKK2)                     | **Not reachable**, with the bridge's reason. Its streams keep retrying with backoff, and its first reading clears it |
| A remote whose host revoked this computer                                          | **Revoked**                                                                                                          |
| This computer with no local project open                                           | **No project open**                                                                                                  |

A selected machine that disappears falls back to This Computer.

### Layout

Wide layouts keep both Systems rails. On a phone, the toolbar opens the Machines sidebar as an
overlay. Activating a machine row selects that machine, closes the sidebar, and pushes Machine
Details onto the compact Workbench stack (HS2-AZTESX, HS2-R3J2E7). The toolbar keeps the selected
machine’s name and kind. Toolbar Back, browser Back, or Escape when no other control owns it
returns to the selected machine’s Systems workspace.

- **Left rail (`SystemsSidebar`).** Two sections:
  - **Machines:** one Kerf `ListItem` per machine, with its kind and running AI sessions. A
    connected machine shows a bare Kerf `Gauge` of its CPU (warning at 80%, danger at 95%). A
    machine without readings shows a Badge instead: Offline or Revoked.
  - **AI Tool Capacity** (HS2-AHG7HW): each tool and account across the open orchestration
    projects. It shows the state as a Badge and the session cap and budget as a quiet line.
- **Workspace (`SystemsView`).** The selected machine's This Mac cards (`StatsThisMac`): disk,
  memory pressure, CPU with its per-core meter and sparkline, and power. The cards' context line
  names the machine as This Computer or Paired Remote. Below the cards:
  - **AI Tools:** each tool, its version, and how many of its sessions run there, with a badge:
    **Signed In**, **Signed Out**, or **Not Installed** (HS2-S1FEYY). A tool whose machine cannot
    tell whether it is signed in (an older host, probing off, no declared status command, or a
    check that did not finish) shows **Installed**. Tools that are not installed are listed last.
    A Signed Out tool is not placed on this machine (HS2-ZRPZJJ); an Installed one (unknown)
    still is. Opening Systems asks each machine to re-check a Signed Out tool at once (its first
    capacity read sends `sign_in_recheck=now`; the machine skips it when it checked within fifteen
    seconds), and while work waits on a signed-out tool the machine re-checks on its own backoff, so
    a person who signs in sees the badge change and the work start within a minute or two
    (HS2-P2TCQS, docs/26 §26.10).
  - **Capabilities:** System, Processor (with core count), GPU, and Memory (free of total).
  - **Toolchains:** each installed toolchain and its version.

  Only This Computer offers the new-disk Monitor/Ignore choice, because that choice acts on this
  app's own server.

- **Right rail (`SystemsInspector`).** The machine's name and kind as the title, then:
  - **Admission by Project** (HS2-5H8R0N). Each site of an open local orchestration project
    whose destination is this machine appears here. A home site is named by its project; another
    site is named "Project · Site". For each, Systems asks the same admission question as the
    orchestration inspector (HS2-JF3EA3): one session of each tool the policy lets run there.
    - **Badge:** the best answer: "Can start N now", "Can start N of M", Refused, Checking, or
      Unknown. When the policy allows no tool there, the badge says "No AI tool allowed here".
    - **Quiet line:** each tool's answer and why. A tool signed out on the machine reads
      "Claude: Refused · signed out there" (HS2-ZRPZJJ); another signed-in tool still sets the
      badge.
    - **Without a placed project:** the rail says "No orchestrated project runs on this machine",
      or, with no orchestration project open, how to see one.
  - **AI Sessions Here.** Each running AI session is named by its terminal when this app shows
    it, with a Working or Idle badge.
  - **Placement Limits** (HS2-5H8R0N). These are the machine owner's own limits from its capacity
    snapshot's `owner_limits`: Sessions per Machine, Free Memory Floor, CPU Ceiling, and Free Disk
    Floor. An unset limit reads "Set by each project". A host that does not report its limits says
    so.

### Live data (no fixed-interval polling)

| Reading                                                   | Source                                                                                                                                                         | How it stays current                                                                                                                                                                                                                                                                     |
| --------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Host health (the cards)                                   | The pushed host-health resource: this server's, or the remote tab's (HS2-DTAVQA, HS2-K4DY5G)                                                                   | Re-read on each `host_health` change event and on stream resync                                                                                                                                                                                                                          |
| Host health of a remote without a tab (HS2-CMXKK2)        | `GET /__hotsheet/remotes/{binding}/machine/host-health`                                                                                                        | It has no change stream, so it is read when its capacity stream starts and again each time that stream answers with a new version                                                                                                                                                        |
| Live CPU (selected machine only)                          | `GET /host-health/cpu?after=<seq>` through that machine's tab (HS2-CPFBWP)                                                                                     | Genuine long poll. Selecting another machine starts a fresh feed, because a sequence belongs to one server. A host without a per-core reader answers `unsupported` once and the feed stops.                                                                                              |
| Capabilities, AI tools, AI sessions, free memory and disk | Checkout-scoped `systems_capacity` topic on the shared host channel (HS2-5K3XFW, docs/40 §40.10)                                                               | Follows the latest value when the project host advertises this topic. A single signed-in status recheck on opening uses the existing hosted capacity endpoint. Older hosts, a host that cannot supply the topic, and paired machines without a tab use the versioned capacity long poll. |
| AI Tool Capacity                                          | `GET /checkouts/{owner}/orchestration/tool-capacity`                                                                                                           | Read once each time the screen opens                                                                                                                                                                                                                                                     |
| Placement Limits (HS2-5H8R0N)                             | The capacity snapshot's `owner_limits`                                                                                                                         | The same capacity stream: the owner's admission limits are part of its version                                                                                                                                                                                                           |
| Admission by Project (HS2-5H8R0N)                         | Each open orchestration project's `GET .../orchestration/sites` and `GET .../orchestration/policy`, then `POST .../targets/{target}/admission` per usable tool | Sites and policy: read on opening and when the open orchestration projects change. Admission: asked for the selected machine on selection and again only when its capacity `version` changes                                                                                             |

A remote without a tab reads its live CPU and capacity through the bridge's machine path
(`/__hotsheet/remotes/{binding}/machine/host-health/cpu` and
`.../machine/checkouts/machine/target-capacity`), with the same long polls (HS2-CMXKK2).
The hosted capacity fallback is `GET /checkouts/{checkout}/target-capacity?after=<version>&wait_ms=8000`
(HS2-J8PRTV, HS2-P5GTSW). It answers when capacity changes or after eight seconds. Failures
keep the last snapshot with an out-of-date banner and back off exponentially from 1 s to 30 s.

These streams run only while Systems shows on a visible page. Leaving the screen or hiding the
page aborts them.

The headless equivalent of the capacity read is `hotsheet-cli orchestration capacity show
--checkout <id> [--after <version> --wait-seconds <n>]`. Host health has its own HTTP routes
(docs/host-health.md). Systems adds no server route; the bridge's machine path (HS2-CMXKK2) only
forwards those existing reads.
