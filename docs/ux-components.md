# UX component catalog

`HaltedSessionPopup` (HS2-E6KAWY, HS2-AFZ6SX) uses an app-owned native top-layer dialog
with the same compact card structure as permission popups: session and project identity,
a danger status row, a contained error detail, quiet dismiss/pause actions, and one
primary **Open session** action. Its stylesheet owns viewport placement and the card's
content layout. The `/ux-demo?component=halted-session-popup` entry exercises
the three actions and restore control; production owns episode acknowledgment, routing,
permission priority, and app-wide pause. See [client requirements](06-clients.md).

`NotificationCard` (HS2-XS71FB) is the shared frame under permission requests and halted
sessions. Its `/ux-demo?component=notification-card` entry (HS2-V2G3W1) shows every
elevation (`popup`, `list`, `flat`), both footer layouts (`wrap`, `stack`), and the prose,
code, and bounded details appearances, with consumer-supplied footer actions.

`CorruptTicketInspector` (HS2-QQW6CT) is the right-rail recovery panel for an unreadable
ticket file. Its `/ux-demo?component=corrupt-ticket-inspector` entry (HS2-6M6VM2) shows
the unreadable and update-required states plus a remote device, where the host-only Reveal
control is disabled with its reason (HS2-TYS5SS). Reveal and AI repair update fixture state.

> **Partial cross-client inventory.** The web client and Tauri host share the shipped
> components in `clients/web`. Entries identify production wiring, demo coverage, and
> planned surfaces. The
> [list-mode wireframe](design/exports/Main%20Interface%20Wireframe%20-%20List%20Mode.png)
> and its structural SVG record the original information architecture.
> [Client requirements](06-clients.md) describe current behavior.

Kerf's installed `@kerfjs/ui/docs/interaction-conventions.md` and linked
`design-philosophy.md` govern shared composition and review. Hot Sheet's
[UI conventions](ui-design-philosophy.md) and [platform decisions](design-guidelines.md)
record product-specific contracts and deviations.

Hot Sheet will build the browser implementation first for rapid UX iteration, then
host it in Tauri and implement a closely corresponding native macOS SwiftUI client.
The browser exposes the real production components at `/ux-demo`, backed by a
deterministic mock service. Demo interactions should communicate intent even before
their server integration exists. Development and production hosts always serve the
catalog. Production loads it as a separate on-demand chunk ([06](06-clients.md) §6.3,
HS2-ZF70Y9, HS2-EF4BGZ).

## 1. Shared component architecture

Web and SwiftUI should share the same **conceptual component tree**, responsibilities,
state boundaries, and user-facing vocabulary. A `TicketRow`, `TicketInspector`, or
`TerminalDrawer` should mean the same feature on both platforms. They do not need to
share rendering mechanics or reproduce one another's primitive hierarchy.

The planned iOS and iPadOS client shares these feature names, state boundaries,
and action outcomes. The native tab bar or sidebar, sheets, and system surfaces
present the same ticket, search, and permission features. Their actions use the
same capability checks and server-confirmed outcomes. See the
[iOS and iPadOS platform plan](design-guidelines.md#ios-and-ipados-client-step-4).

| Feature component             | Web implementation                                   | macOS SwiftUI implementation                      |
| ----------------------------- | ---------------------------------------------------- | ------------------------------------------------- |
| Application shell and regions | Kerf composition, CSS grid/split panes               | `NavigationSplitView`, split views, window scenes |
| State and API resources       | Kerf signals, array signals, resources               | observable models and async API services          |
| Standard controls             | Cherry-picked Web Awesome Core elements              | Native SwiftUI controls                           |
| Lists and selection           | Kerf virtualized list + semantic rows                | `List`/lazy containers + native selection         |
| Menus, dialogs, drawers       | Web Awesome primitives where suitable                | Native menus, sheets, popovers, inspectors        |
| Terminal viewport             | Imperative terminal widget behind a Kerf `ref`/scope | Native terminal surface wrapper                   |

Rules across client implementations:

- Components receive typed view state and emit semantic actions; they do not call
  provider-specific ticket APIs directly.
- Provider capabilities determine whether an action is shown, disabled, or explained.
- Server data is authoritative. Optimistic client state must reconcile with HTTP and
  WebSocket results.
- Selection, focus, keyboard commands, accessibility labels, loading, empty, error,
  disconnected, permission-denied, and unsupported-capability states are component
  responsibilities—not afterthoughts added only to a screen.
- Platform conventions may change presentation while preserving the same feature
  boundary and outcome.
- All decorative/symbolic iconography uses official Lucide icons through a shared
  platform renderer. Never use emoji, geometric Unicode characters, dingbats, or
  other font glyphs as icons. Hide decorative icons from accessibility when adjacent
  text carries the meaning, and name icon-only controls. Ask the maintainer when
  multiple Lucide metaphors are materially plausible.
- A tinted web icon takes its color through the `LucideIcon` `color` prop (Kerf
  5.0.0-beta.75; HS2-GQ57YW), never through CSS `color` on the icon or on a wrapper
  that exists only to tint it. Use `uiColor('<x>-on-<y>' | 'text-quiet' | …)` for
  semantic foreground tokens, `foregroundColorVar('--var')` for fill tokens and
  app state variables such as `--hs-ticket-state-up-next`, `--command-text-color`,
  or `--permission-accent`, and `foregroundColor(value)` for a stored customization
  color. Compute state-dependent tones in the component rather than with
  `[data-state]` selectors. An icon that should match its surrounding text, or an
  interactive control's own hover, pressed, or danger states, keeps inheriting
  `currentColor`. `icon-policy.test.ts` rejects a CSS `color` on a single-icon
  wrapper. `LoadingSpinner` also accepts a `color` prop (Kerf 5.0.0-beta.76;
  `KF-T7KCGB`); the live-claim spinner uses it for row and notice tones.
- Cursor semantics communicate the interaction under the pointer: pointer for
  clickable/selectable targets, text for editing, not-allowed for disabled controls,
  appropriate grab/resize cursors for direct manipulation, and platform default for
  non-interactive content. Style Web Awesome controls through documented CSS parts.

## 2. Application shell and navigation

### 2.1 `AppShell` — feature floor, demo built

The **built demo** composes the current production sidebar, tabs, connection banner,
header, ticket workspace, and inspector into a desktop shell. The supported AppShell
floor is **1024 × 600 CSS pixels**; native hosts must enforce the
same minimum window content size rather than asking the shell to compress below it.
The macOS desktop host sets a 600 px minimum content height. Tauri's visible title bar
overlays a full-size content view, so the host raises the frame minimum by the title bar's
height and the web content itself stops at 600 px (HS2-Z2ZZ40). Its minimum width is 360 px,
because windows narrower than 1024 px use the phone layout, which has no floor. Below 600 px
the desktop shell would clip its bottom, including the Project sidebar footer and page dots
(HS2-K0DMGD).
The production browser shell inherits that floor from the shared AppShell stylesheet;
screen-level CSS must not replace it with a smaller minimum.
AppShell configures the components it composes through props rather than cross-component CSS
(HS2-DR549A):

The Workbench main Pane uses `appearance="sunken"` for the ticket work surface. The work area
and workspace scroller are transparent so Web Awesome's semi-transparent lowered color is painted
only once (HS2-7G8PZ3). Other lowered surfaces in the component catalog and standalone controls
retain their own backgrounds where they do not cover the Pane's work surface.

- **`presentation`.** `framed` (the default, as the UX demo stages it) draws a bordered window. `viewport`
  fills its container edge to edge; `MainShell` passes it for the application root, so no global
  stylesheet restyles the shell.
- **`workAreaFocusRing`** (default `true`). The runtime turns it off while a magnified terminal, a
  top-layer overlay hosted inside the work area, owns focus, so the ring never shows through that
  overlay's scrim.
  The ring follows keyboard focus only: it shows while the work area or a control inside it
  matches `:focus-visible`, never after a mouse click, although WebKit focuses the work area
  itself on any row click (HS2-MR4P4X). A row's own focus ring is unaffected.
- **Demo settings (HS2-8ZJMCE).** The AppShell UX demo's settings expose both props: a
  Presentation select (Framed / Viewport) and a "Top-layer overlay open" checkbox that turns the
  work-area focus ring off, with Reset restoring the framed, ring-on defaults.
- **`mobileView` (HS2-T35VN7).** On a phone, this prop replaces `pageHeader` with AppShell's own
  view-switcher header. The header is Kerf's compact borderless toolbar `Select` (named
  `mobile-view`, placed by `.app-shell__mobile-view`, HS2-0SARDD) beside the view's `action`.
  The app runtime passes the view `value`, the `choices`, and the action as a
  `TicketViewActionSpec`, the same spec `projectTabAction` takes (HS2-PNCDAE). AppShell renders it
  with `TicketViewAction`: the new-ticket launcher, or `EmptyTrashAction` in Trash. The runtime no
  longer renders either component's classes. The demo's "Phone view header" setting shows the header. Switching
  its Select to Trash swaps in Empty Trash, and Reset turns the header off.
- **Project strip.** AppShell renders `ProjectTabBar` with `surface="default"`. It sets
  `divider` only in terminals mode, where no page header sits between the strip and the work area.
- **`--hotsheet-scroll-end-inset`.** The workspace sets `data-bottom-edge` from its own `mobile`
  and drawer props. It publishes this app scroll-end token: the home-indicator inset while the
  phone column reaches the screen's bottom edge, else `0px`. The workspace and each
  `TicketBoardColumn` scroller add it to their own bottom padding and scroll padding (HS2-4A29RR).

Sidebar and inspector splitters are keyboard/pointer adjustable, remain present until
the user explicitly collapses them, and never auto-hide at viewport breakpoints. Sidebar
regions never resize below 250px. Production pointer drags update splitter geometry once per animation frame and
commit a single render when released; the active region carries Kerf's `data-resizing`
state so its content motion is suppressed without application CSS. Pointer and keyboard sizes persist locally across
reloads. Both sidebars animate between visible and collapsed states; their restore
controls live at the matching leading/trailing edges of the center-column toolbar,
never in ProjectTabBar. Start-edge inspector resizing correctly mirrors end-edge sidebar resizing. Composed
WorkspaceHeader search retains its expand/autofocus/filter/empty-blur
contract. Project settings replace the project-summary sidebar with an HS1-style
category navigator for Ticket sources, Commands, Permissions, and Column view; the
selected category alone occupies the workspace and names the shared page header without
a duplicate workspace title. Settings shows the standard empty inspector placeholder and
disables ticket-view actions.
Stats never shows or hides a rail on its own (HS2-MGQDY2): on wide layouts both rails keep the
visibility the user left and show empty-state placeholders (stats filters on the left, statistic
details on the right); a phone shows the stats page alone. Global Terminal Dashboard replaces
the project sidebar with a resizable operations sidebar and keeps the ticket rail at the
right; both regions remain explicitly hideable and restorable. It owns the top-level arrangement.
The project-scoped list/column workspace also composes the real `QuickTicketComposer`
immediately above its ticket collection, matching the wireframe; settings and global
dashboard modes omit it.
AppShell composes Kerf's `Workbench` (`id="app"`, HS2-P289N2): the sidebar is the
`leftRail`, the inspector or ticket rail the `rightRail`, and the terminal drawer the
`bottomDrawer`, each configured through the panel contract — `separator`,
`collapseMotion="slide"` (rails) or `"fade-slide"` (drawer), inline/overlay `presentation`
for the app's own mobile switch (`responsiveOverlayAt="never"`), popup-aware
`contentOverflow`, `resizable` bounds, and a `restoreControl` in the drawer's
`restorePosition="bottom-end"` corner. The Workbench derives the panel ids
`app-left-rail`, `app-right-rail`, and `app-bottom-drawer`; `wireWorkbench` drives and
persists the rails' sizes, while the drawer keeps the app's own drag for its measured
maximum and drag-past-minimum collapse. The left rail is a Workbench toolbar panel
(HS2-RWGQWN): `ProjectSidebar`, `SettingsNavigation`, `NotificationNavigation`, and
`TerminalOperationsSidebar` each export a `…Panel()` builder returning `SidebarPanelParts`
(`src/components/sidebar-panel.tsx`: toolbar, standard `toggle`, content, footer, Pane
config), the shell spreads them into the rail through `workbenchSidebarPanel()`, and the
Workbench renders the panel's toolbar with the collapse toggle and relocates that toggle into
the workspace toolbar while the rail is collapsed; the standalone components render the same
parts as a Kerf `Pane` through `SidebarPane` for the catalog. The right rail is a Workbench
toolbar panel too (HS2-QQW6CT): `ticketInspectorPanel`, `ticketInspectorSkeletonPanel`,
`ticketInspectorPlaceholderPanel`, `notificationInspectorPanel`, and `corruptTicketInspectorPanel`
return `SidebarPanelParts` with an optional fixed `header` (Kerf `KF-ZBW7MS`) and the shared `inspectorToggle()` (`toggle-ticket-inspector`), routed by
`ticket-inspector-surface.tsx`; the shell spreads them into the right rail and composes no Show
inspector control of its own. Because the Workbench owns the panel's Pane root, the inspector's
identity (`data-ticket-slug`, `data-needs-review`, `data-presentation`) and attachment drop
target live on its app-owned `ticket-inspector-header` and `ticket-inspector-body` wrappers, and
inspector CSS scopes to those wrappers. The standalone components (`TicketInspector` for the
reader modal and the catalog) render the parts inside their `[data-component]` card through
`SidebarPane`; `collapseControl` mirrors the rail toggle in the catalog. `terminalTicketRailPanel`
returns `NavigationPanelParts` instead (HS2-FY06N4, Kerf beta.66 `KF-WW33YJ`): the shell's right
rail becomes a `WorkbenchNavigationPanel` (through `workbenchRailPanel`) whose controlled NavStack
has a root view (project selector in `leading`, controls and heading as the pinned `header`, the
ticket collection on the sunken scroll surface) and, once a ticket is open, a `ticket:<slug>`
view built from that ticket's `ticketInspectorPanel` parts. The runtime wires `wireNavStack` to
the mounted stack, and its Back pops the app-owned rail screen. `mobile-side-panels.css` is gone.
Magnified terminal mode suppresses side-panel
separators through the typed policy, and terminal focus mode lifts the drawer through the
public `--kui-workbench-popup-z` token instead of descendant CSS. The main column (shell
toolbar, project tab strip, banners, page header, work area) stays app-owned as the
Workbench's `main` (HS2-4Y6SM9).
The composer wrapper owns equal top and bottom inset around the creation surface. When
it is present, the scrolling workspace removes its own top padding so list and board
presentations receive one gap rather than two; composer-free settings, Archive, and
global surfaces retain the workspace's normal top inset. The board remains edge-to-edge
on its horizontal and bottom edges.
The composed project sidebar uses the same white surface as the inspector, while the
ProjectTabBar adds no redundant background or top separator. Busy indicators preserve
their visual center throughout rotation. The composer title input and category select
share one control height.
and responsive behavior of:

- `ProjectSidebar`
- `WorkspaceHeader`
- `ProjectTabBar`
- `Workspace`
- `TicketInspector`
- `BottomDrawer`
- global overlays and notifications

Supporting components:

- `ResizableRegion` — **demo built**: horizontal and vertical accessible splitters
  with pointer/keyboard sizing, clamped ranges, and collapse/restore without losing
  the restored size. The demo wires its regions through Kerf's `wireResizableRegions`
  (HS2-KB5PJQ): pointer drags update the region's CSS geometry directly and commit
  reactive state only on release (`onCommit`), so large ticket collections are not
  rebuilt for every pointer event; arrow keys step 16 px, Shift+arrow 64 px, and
  Home/End jump to the bounds. Sidebar, inspector, and bottom-drawer sizes are local
  UI state. The catalog's tab strips likewise use the application's `wireTabBars`
  wiring (manual activation, drag and Alt+Shift+Arrow reorder, edge autoscroll).
- `ConnectionStateBanner` — **demo built**: connecting, reconnecting, offline,
  incompatible-server, and authentication variants with state-specific Lucide icons,
  live-region semantics, details, and relevant recovery actions.
- `ConnectionDetailsDialog` — **demo built**: every compatible-skew, stale-source,
  old-server, old-client, and unavailable-metadata state using the shared Toolbar heading
  and `ValueTable` presentation. Safely recoverable details dismiss through the native
  popover light-dismiss behavior rather than a redundant Close action. Its body uses the
  canonical 24 px major-region rhythm; narrow metadata rows use 8 px insets and 4 px between
  their connected key/value pair (HS2-4Y6SM9). Kerf `PopoverDialogSurface` owns the native
  popover chrome, the 672 px viewport-capped width, the `aria-describedby` summary link
  (`describedBy`, KF-SKVEQW), and the embedded demo flow; the app-owned
  `native-popover-dialog.css` was deleted with that move (HS2-F3F44W).
- `ProjectDialog` — **demo built**: local folder/store inputs and remote server-known
  checkout choices retain native Web Awesome dialog/input/button behavior while the
  app-owned composition uses 16 px dialog spacing, 8 px field/action clusters, and 4 px
  connected remote-row text/list spacing. Remote choices use multiline ListItem rows with
  shared padding and character-wrapped full paths in a width-constrained scrollable list.
  The interactive demo covers local/recovery/busy and remote populated/loading/empty/error
  transitions, reopening, and keyboard selection (HS2-XX5Y2X).
- `ProjectSourceChoiceDialog` and `DesktopRemoteDialog` — **demo built**: the trusted desktop's
  project-tab `+` first asks for a Local Project or Remote Project; the remote dialog pairs a
  server address through one-time host approval and lists approved servers as multiline
  `ListActionRow`s. Long origins wrap below their server names (HS2-28EC8R). Rows support
  Retry and an Edit/Remove overflow menu, TLS paths sit in a Kerf `Disclosure` (HS2-A5CKQS),
  and the reviewed server's projects open with its effective HTTP or HTTPS protocol.
  A phone browser keeps the one-host `RemoteProjectDialog`. The interactive demo walks choice,
  servers, add-server form, awaiting approval, remote projects, and connection error with
  synthetic hosts only (HS2-BT4KN6).
- Dialog/page heading compositions and `ValueTable` — **demo built**: direct divider-free
  `Toolbar` rows put an optional icon `ToolbarControlGroup` and extra-large `ToolbarText`
  in the leading zone, with named grouped controls in the trailing zone. Supporting copy
  is the `ToolbarText` `description` (with `descriptionId` where a host needs
  `aria-describedby`), so Kerf owns its alignment, truncation, and the row/control geometry
  and no heading stylesheet remains (HS2-XHC39W).
  `ValueTable` supplies the bordered metadata surface while `ValueTableRow` supplies aligned
  label/value geometry and inset separators; consumers do not hand-author raw definition-list
  rows; the connection-details, HS1 migration, and catalog compositions all use that row
  contract directly (HS2-1YABZ8). These compositions use APIs available in beta.24 and do
  not depend on the removed upstream heading wrapper (HS2-AGDJ6E, HS2-72Z7CB).
- Drop routing — there is no single `GlobalDropTarget` component. Each drop target owns
  its own delegated handler and accepts only the drags it supports, so an unsupported file
  or text drag keeps the browser default (HS2-R6P8MZ). Ticket drags go to sidebar views and
  board columns (`ticket-drop-target.ts`, HS2-G8EK08), ticket groups and the ungroup zone,
  status targets, Duplicate, and the new-ticket launcher and composer
  (`interactions/shell-and-global.ts`); another project's tab copies the dragged tickets
  there (HS2-6KNWYT). OS file drops stage into the composer, the attachments panel, a
  ticket row, or another project's composer through its tab (HS2-Z2KY20). Each target
  shows its own drop highlight from a signal, and project tabs show a separate file
  highlight; see [06-clients.md](06-clients.md).
- `FocusCoordinator` — predictable keyboard traversal and restoration after overlays.
- `WindowChrome` — native traffic lights/titlebar accommodation in Tauri/macOS; absent
  or adapted in an ordinary browser.

### 2.2 `ProjectSidebar` — feature floor, demo built

The left region in the wireframe, scoped to the selected project/store connection.
The **built demo** composes the five production boundaries below into a full-height
sidebar with the drive action anchored at the bottom and shared controlled state. In
AppShell, its collapse control sits in a shared Toolbar exactly matching the center
and inspector toolbar height/padding, without the intentionally omitted bottom divider.
The sidebar's trailing separator remains visible. Collapsing slides the fixed-width
sidebar content offscreen while the main region resizes, avoiding compressed content,
and moves the restore control to the leading edge of the main toolbar. A
direct horizontal resize handle changes the demo height by pointer or keyboard so the
scrolling content region can be reviewed without moving the Drive control.
The collapsed terminal drawer's floating restore action is likewise positioned by the
main column rather than the viewport, keeping it aligned with the workspace when the
inspector is open (HS2-3ZGWMN).
All project-sidebar content follows two explicit rails: full-row highlight layers are
inset 8px from each sidebar edge, while visible text and icon slots use an 8px content
inset inside that layer. Transparent idle rows retain the same highlight geometry.
With Kerf beta.24, menu icons occupy an 18px slot and labels follow after 8px.
Standalone toolbar/footer icons retain a 44px highlight target even when their
background is hidden (HS2-2P8N8D).
Immediately above Drive, a centered `M open, N up next` summary is derived from the
already-loaded project tickets. Open is the active-work axis (exactly Not Started +
Started; Backlog is excluded), while Up Next counts only workflow-open
tickets carrying the Up Next flag. It updates with the same reactive ticket collection and
does not introduce polling or another network request.
The chat toggle beside Drive is Kerf's icon-only, rounded `Button` with a controlled pressed
state and the disabled `not-allowed` cursor (KF-HJD6XB, HS2-Q5ZZFF). It carries a solid,
compact, danger-tone Kerf `Badge` with the unread AI
chat count (`99+` past 99) on its top-end corner. An app-owned wrapper places the badge, and its
props configure it. The badge overhangs only the top edge because the rail's resize separator
covers anything past the button's end. The demo's Unread chat messages setting shows none, 3, and
120 (HS2-59CXAC).

- `GlanceGauge` — **demo built** (`components/glance-gauge.tsx`, HS2-CVE3SK; designed on
  HS2-CT5EWR): a speedometer for one live rate, its needle sweeping a 240-degree arc scaled to the
  series' own 24-hour peak (a reading above the peak pins to the end). `variant="full"` draws ticks
  plus the value and unit in the dial; `variant="bare"` is arc, fill, and needle only, at chip
  height (`size="chip"`, 40px) or `medium` (88px). Its hover title is also its accessible name:
  label, reading with unit, and 24-hour peak (HS2-7CS5A4). `tone="brand"` (blue) means tokens/min and
  `tone="success"` (green) tickets updated/h; `palette="standby"` overrides both with the dark red
  on black `--hs-standby-*` tokens. The needle and fill animate only when the value changes, and
  not under reduced motion. Kerf has no gauge (KF-Y0XT2R), so this is an app-owned visualization.
  Data wiring belongs to the glance surfaces (HS2-JTTQMY and its consumers).

- `GlanceSparkline` — **demo built** (`components/glance-sparkline.tsx`, HS2-ERTNJ7): a small trend
  line over a soft area, scaled to its own maximum, with its values in the hover title and
  accessible name and no text on its face. Tones: `neutral` (calm default), `brand`, `success`
  (tickets updated), and `warning`. An all-zero series draws a flat baseline. Kerf has no sparkline,
  so this is an app-owned visualization like `GlanceGauge`. An optional `max` fixes the scale, such as
  100 for the CPU sparkline (HS2-RBFR94).

- `CpuCoreMeter` — **demo built** (`components/cpu-core-meter.tsx`, HS2-CPFBWP): a per-core CPU busy
  meter for the This Mac CPU card, one LED column per logical core lit from the bottom in fifths, the
  top segment in the warning tone. Values are in its title and accessible name. It narrows to its
  container on machines with many cores. Kerf's `Gauge` shows one value, so this is an app-owned
  visualization. With core kinds from the live feed it draws the highest tier first, the second tier at
  three quarters width and a third at half, with a wider gap between tiers. Its title names each core's
  tier, using the OS's name when the host gives one, such as Super and Performance on an M5 Pro
  (HS2-MS8V19, HS2-DZT1E2). Its `pending` form draws every column unlit and is named "N cores: waiting
  for a reading"; Host Stats shows it while a newly selected host's first live frame is on its way
  (HS2-A7E4H1).

- `StatsRightNow` — **demo built** (`components/stats-right-now.tsx`, HS2-ERTNJ7,
  docs/34-glance-surfaces.md §34.8): the Stats page's **Right now** section above Ticket flow and
  usage. A scope and freshness line ("All projects · live over the change stream · data as of …"),
  then a Kerf `Grid` of framed `ContentItem` tiles: the full tokens/min `GlanceGauge`, tickets
  updated in the last 60 minutes with a `GlanceSparkline`, completed since today's UTC midnight
  (shown once analytics load), Needs you (the only tile that tints, `appearance="warning"`, and only
  when non-zero), and workers live versus expected. Then the **Projects** table. No `main` CI tile
  until the live state carries CI (HS2-M8HHEA). The demo's settings choose the scope and a mixed,
  all-normal, or empty scenario.

- `StatsProjectsTable` — **demo built** (`components/stats-projects-table.tsx`, HS2-ERTNJ7): one row
  per live store, sorted by need (Halted, Stalled, May be stuck, Waiting on you, Active, Stopped,
  then longest without progress). Columns: state glyph (`LIVE_STATE_ICONS`) and word, project,
  current work (ticket and phase; `final_testing` reads "final testing (CI)"), last progress, ETA
  overrun, and a 12-hour token `GlanceSparkline` with the current tokens/min (HS2-TRZGT3; no queue runway, HS2-5A83MR), then the one unstick action: **Answer** opens the first waiting
  ticket through `open-linked-ticket`, and **Open Terminal** opens the project's halted (else first)
  terminal through `open-terminal-project`. A row with no open project or terminal has no action. A
  native table (Kerf has no tabular-data component) that scrolls sideways inside its own container.

- `StatsOvernight` — **demo built** (`components/stats-overnight.tsx`, HS2-9AN4DN; mock `m3-stats-right-now`;
  [34-glance-surfaces.md](34-glance-surfaces.md) §34.8): the Stats Overnight swimlanes. Kerf `Row`, `Select`
  (inline, compact, named "Overnight Window"), `StateBanner`, `EmptyState`, and `Text` own the header,
  states, and copy. The lanes are an app-owned SVG visualization (Kerf has no swimlane chart): a shared
  name column by subgrid, a track per project with state segments and completion ticks coloured from
  Kerf's semantic ramps, and hour labels that thin on a narrow track. The demo shows the mock night,
  no history yet, loading, and a failed read.
- `StatsThisMac` — **demo built** (`components/stats-this-mac.tsx`, HS2-NS0AYR): the server host's
  health cards on Stats, headed by the host name and "Server host · platform · sampled time". A Kerf
  `Grid` of framed `ContentItem` cards: disk free with rate, time to full, and total; memory pressure
  with swap and its trend; CPU with the top process, the last hour's sparkline (HS2-RBFR94), and,
  while the live feed runs (HS2-CPFBWP), the live busy percent, core count, and `CpuCoreMeter`; one Disk card per other monitored, connected disk and an info `StateBanner` asking
  about each newly detected disk (HS2-NHK8V8); power and sleep (kept awake, on battery, lid
  closed on battery, may sleep when idle); network and thermal only while degraded. A crossed card
  takes `appearance="warning"` or `"danger"`; unsupported or unreadable signals read "Not supported"
  or "Unavailable" with no value. Loading, a failed first read, and a stale snapshot use Kerf
  `EmptyState` and `StateBanner`. The demo's Scenario setting covers each state.
  Systems reuses it with a `context` of "This Computer" or "Paired Remote" and turns the disk
  choice off for a remote (`diskChoices`, HS2-DR0ZSQ).
- `SystemsView`, `SystemsSidebar`, `SystemsInspector` — **demo built** (`components/systems-*.tsx`,
  HS2-DR0ZSQ, docs/06-clients.md §6.13): the Systems screen's workspace, left rail and right rail.
  The workspace is a `Pane` with the selected machine's `StatsThisMac` cards, then AI Tools,
  Capabilities and Toolchains as `ValueTable`s under `ListHeader`s (Capabilities and Toolchains share
  a `Grid` row once each fits 512px, so they keep their columns), an `EmptyState` for a machine
  without readings, and a `StateBanner` for stale readings. The left rail lists machines as
  selectable `ListItem`s with a bare Kerf `Gauge` of CPU or an Offline/Revoked `Badge` as status,
  then AI Tool Capacity as a `ValueTable` with state `Badge`s. The right rail lists AI Sessions Here
  as a `ValueTable` with Working/Idle `Badge`s. Read-only rows use `ValueTable` rather than the
  mock's `ListItem`s, which are buttons. The demo's settings cover each machine kind, loading, a
  failed first read, stale readings, and each AI Tool Capacity state; the App Shell demo's strip
  opens the same screen.

- `ProjectLiveSection` — **shipped** (`components/project-live-section.tsx`, HS2-F788GW;
  docs/34-glance-surfaces.md §34.6): the project sidebar's Live section under the completion chart.
  Compact (the default) is one line of two bare chip `GlanceGauge`s (blue tokens/min, green tickets
  updated/h) and Kerf `Badge` chips with a glyph and a raw number: a problem state, Needs you, the
  worst ETA overrun, each only when it has something to say (queue runway removed, HS2-5A83MR). Every explanation
  is in the chip's title and accessible name. Expanded shows two medium full gauges, centred (HS2-80SWPT), and the `m1`
  detail rows (work state and last-progress age, Needs you, past ETA) as a static variant. There is no
  header bar (HS2-9J6PPR) and no compact/detail disclosure: the Project page renders the passive compact
  line (HS2-NJE8DW), and the toggle, its handler and its persisted preference are retired (HS2-D1QK9S).
  Host conditions past a threshold (HS2-DTAVQA) are full-width Kerf `StateBanner` callouts in both
  modes, 16px below the gauges and badges (HS2-0EQMZZ). Numbers derive in `project-live-summary.ts`; ages re-render from a local render-only clock.

- `HostGauges` — **retired** (HS2-X4CCDQ). The second host readout beside `HostResourceSummary`
  and `HostStatsPage` missed review feedback applied to them (HS2-Y3E10H), so it is gone with its
  demo and catalog entry. Host readings render only through those two components, and
  `eslint-policy.test.ts` (HS2-X4CCDQ) fails on a third renderer. The Live section's host readout
  composes `HostResourceSummary`, naming the host above it when expanded or remote.

- `HostResourceSummary` — **shipped** (HS2-JS0ZQW, `components/host-resource-summary.tsx`). One
  non-interactive framed Kerf `ContentItem` showing the host's CPU, GPU, RAM, and AI usage: four
  columns on the Project sidebar page, the Workspace Grid Gauges page (HS2-Y3E10H), the Live section's
  host readout (HS2-X4CCDQ), and two on Host Stats. A compact readout keeps its four
  cells and one-line slots as values change (HS2-JEFJAC). Unavailable readings say so instead of
  showing zero. The AI rate shows a suffix-scaled value over its unit (HS2-GM2JXQ). Given the readings' `nowMs`, the AI line
  slides on a continuous six-minute axis (HS2-RV6YTR, `ai-usage-trend.ts`). It draws only
  complete 10-second buckets, so drawn history only slides and the right edge never drops
  (HS2-G3FYYM, HS2-2W0XBE). The catalog includes both layouts, the sliding AI line, a busy AI
  rate, and stale or unavailable readings.

- `HostResourceDial` — **shipped** (HS2-5KN88Q, `components/host-resource-dial.tsx`). One usage
  dial: a caption, a Kerf `Gauge` and the percent. `HostResourceSummary` draws CPU and GPU with it,
  and the Host Stats GPU devices card draws one per device. Its `scale` sets the placeholder size and
  whether an unavailable reading reads "Unavailable" or "N/A". A long caption can truncate with the
  full name as its title.

- `StableValue` — **shipped** (HS2-KJH8H0, `components/stable-value.tsx`). A compact numeric
  reading drawn over an invisible max-value template (`888.8 MB/s`, `888.8 ops/s`, from
  `host-hardware-readings.ts`) in the same Kerf `Text` size, with tabular digits, so its slot never
  narrows as the value changes. The template is hidden from assistive technology. A wider value
  still shows whole. Host Stats uses it for the Storage rate and ops/s columns, the Network I/O
  Down/Up columns and, start-aligned beside their arrows, the I/O down/up totals (HS2-Y824Y2).

- `HostStatsPage` — **shipped** (HS2-NJE8DW, `components/host-stats-page.tsx`). The project
  sidebar's second `PagedView` page: Resources, a capacity card per present disk (HS2-TB428B), and
  active network interfaces in an "I/O" box with a fixed Interface/Down/Up grid (HS2-36NG1C,
  HS2-CS9NXD, HS2-7NM16H), in one
  scroll surface. The catalog includes a local host and stale or unavailable readings. Two or more
  GPUs show as a two-column grid of `HostResourceDial` cells with a compact VRAM `ProgressBar` when
  any device has dedicated VRAM (HS2-5KN88Q). The catalog includes identical GPUs with VRAM,
  integrated and discrete GPUs, and four GPUs with shared memory.

- `GridSidebarGauges` — **demo built** (`components/grid-sidebar-gauges.tsx`, HS2-E1AQE8; mock
  `r4-grid-sidebar-page2`): the workspace grid sidebar's gauge-page body. Two medium bare
  `GlanceGauge`s (blue tokens/min, green tickets updated/h, each on its own 24-hour peak, or with
  `scale` on the All projects peaks so project needles compare; the gauge's `scaleLabel` then names
  that scale in its title, HS2-VFQM4D) and the
  group's state glyph (`LIVE_STATE_ICONS`, HS2-CSPKQX) at the row end; the All projects group shows
  no glyph. Values, durations, and causes are only in hover titles and the accessible name
  (docs/34-glance-surfaces.md §34.4). Like `ProjectSummary`, it is a native button that opens the
  group's statistics. Before live state arrives the gauges rest at zero with no glyph.

- `AwayDigestDialog` — **demo built** (`components/away-digest-dialog.tsx`, HS2-JJ9RYN; mock
  `m7-away-digest-light` on HS2-CT5EWR; [34-glance-surfaces.md](34-glance-surfaces.md) §34.9): the
  while-you-were-away digest shown on leaving standby. Kerf `DialogSurface` (labelled, described by
  the time range in a `ListInsetText`), three `ContentItem` tiles in a `Grid` (Need you takes the
  warning appearance while non-zero), one `Row` per event inset by `ListInsetText` with its Lucide
  glyph and a link `Button` for Open or Answer, and a footer with Dismiss and a brand primary "Show
  What Needs Me" shown only while something needs you. The demo opens each scenario from a visible
  trigger and reports which action closed it.
- `StandbyScreen` — **demo built** (`components/standby-screen.tsx`, HS2-EQVZTZ; mocks `m4`–`m6` on
  HS2-CT5EWR; [34-glance-surfaces.md](34-glance-surfaces.md) §34.5): the standby night display.
  Solid black, a very large dark-red `GlanceGauge` for tokens/min, the count of tickets updated in
  the last 60 minutes, a clock, a dim per-project strip, and a freshness line. Only problems
  brighten: Stalled, Halted, and Waiting on you get an amber callout and an amber strip row, and a
  dropped change stream turns the freshness line amber. The clock and count are SVG numerals sized
  to the screen; the layout stacks in portrait (`m6`). In the app it is a manual-popover `<dialog>`
  lifted into the top layer, and the whole surface is the `exit-standby` target; `inline` stages it
  in the catalog. It drifts a few pixels over 20 minutes against burn-in, except under reduced
  motion. Kerf has no ambient display and its tones cannot be this dark, so it is app-owned and
  colours only from `--hs-standby-*`. The demo's settings pick a scenario (all clear, a stalled
  project, one project, connection lost, no live state) and orientation.

- `ProjectSummary` — **demo built**: typed seven-day ticket-completion trend,
  completed-today count, and current in-progress count. The ambiguous day-over-day
  percentage from the wireframe is intentionally omitted. Zero-completion days retain
  a one-pixel neutral baseline mark so all seven day positions remain visible. Production
  derives each bar from ticket completion timestamps in the corresponding local calendar
  day. Its optional explicit chart maximum lets a comparison owner place several instances
  on one shared numeric domain while retaining safe local scaling elsewhere. Brand and success
  chart-tone variants let an aggregate read separately from its constituent projects. An optional
  aligned background trend draws a slightly wider neutral bar behind each foreground bar, so a
  project can show its contribution against an aggregate without adding another chart. A `size`
  variant is `default` or `compact`: compact is a shorter (68px minimum, 44px chart) summary with `--kui-space-s`
  padding, used for the per-project groups stacked in the terminal operations sidebar
  (HS2-4APEJP). The tones, the background trend, and both sizes appear in the catalog. Hosts inset
  the summary with their own wrapper, as the project sidebar's `project-sidebar__summary` does, and
  never restyle its root. The whole summary is an accessible action that opens the selected project's
  statistics surface. It exposes a pressed state while that project's Stats view is open; the
  selected project tab stays selected while the global Stats switch stays unpressed. Switching
  projects keeps the project Stats surface open for the newly selected project, and reselecting
  the current project tab returns to its last ticket list or column view (HS2-JK3DXP).
  HS2-38RJMK owns the full charts behind the current placeholder.
  - `ProgressSparkline` / compact status histogram
  - completed and in-progress counts
- `TerminalOperationsSidebar` — **demo built**: the Terminal Dashboard's left rail
  reuses `ListHeader` and a `size="compact"` `ProjectSummary` for each open project. When two or more
  projects are open, an `All projects` group precedes them and sums aligned trend days,
  completed-today counts, and in-progress counts. The maximum summed daily value becomes the
  shared scale for the aggregate and every constituent chart, making cross-project bar heights
  directly comparable. The aggregate remains a standalone success-green chart; every brand-blue
  project chart repeats the aggregate trend as a neutral-gray background silhouette, keeping the
  absolute scale visible at each day and project. Each summary opens statistics for
  that project; the aggregate opens cross-project statistics. The component consumes
  the already-loaded ticket rows and does not introduce polling or network requests.
  Its pages (HS2-E1AQE8, docs/34-glance-surfaces.md §34.7) render every group through one
  `GridSidebarGroup` (list header, divider under All projects, page body), so only the body
  differs: **Completion** (the summaries above), **Gauges** (`GridSidebarGauges`), and **Triage**
  (`GridSidebarTriageRow`: a Kerf `ListItem` with the state glyph, state word, and current
  `ticket · phase`, sorted by need, Stopped quiet, durations only in the title; the All projects
  group lists Needs you when non-zero and workers live). The catalog's Page and Live State
  settings show each page with and without live state.
  The pages sit in a Kerf `PagedView` (HS2-EZSQDF) that fills the rail: swipe, trackpad scroll,
  dot click, and arrow keys change the page, the dots float fixed at the rail's bottom, and each
  page scrolls beneath them. `features/terminal-operations-surface.ts` owns the page signal,
  persists it per viewer, and wires `wirePagedViews` on the app root; the catalog demo wires the
  same helper and mirrors the page in its Page setting.
- `RepositorySummary` — **production built**: one accessible branch/status action with
  Kerf `Row` and `Text` ahead/behind metrics and a compact `Badge` for uncommitted changes.
  The branch tail keeps app-owned truncation so long paths remain identifiable.
  - `BranchChip`
  - unpushed and uncommitted counts
  - opens the production repository-status master/detail dialog with value-cell branch
    metadata; scrollable staged/unstaged/untracked/conflicted file views with Git-letter
    badges and middle-truncated paths;
    double-click, keyboard, copy-path, and host-native reveal actions; and a Commits view
    that reuses Code Review difftool/range presentation. The dialog is composed from Kerf
    components rather than restyled (HS2-HBFXQY):
    - views are `ListHeader` plus `ListItem`s with their counts in `status`;
    - files are divided `ListActionRow`s with a `Badge` status letter and a trailing actions button;
    - empty and busy states are `EmptyState`; errors and the compact state summary are `StateBanner`s;
    - the pointer-anchored file menu is a context-mode Kerf `PopupMenu` inside the shared
      with its own `anchor` (HS2-H4JZDQ), rendered only by the surface that opened it;
    - Kerf `Pane`s own every inset and scroll owner.

    App CSS keeps only the popover's viewport-relative size and the middle-ellipsis path.
    The complete dialog is represented as an embedded production component in `/ux-demo`
    (HS2-RPVFA4, HS2-323XHG, HS2-Z0TSX4).
    Its catalog-only example stack and fixture wrapper also opt into shrinking, keeping the
    embedded dialog and both heading toolbar actions inside the detail pane at 1280px and in the
    constrained layout without changing production popover sizing (HS2-MCHTAW).
    At phone widths up to 600px, view navigation stacks above the independently scrollable
    detail pane; repository metadata remains reachable by scrolling the navigation pane,
    and the A/B comparison prompt and Open action remain visible at 390px (HS2-B2MD8Z).
- `RepositorySetup` — **production built**: initialize a project folder's Git repository and
  optionally connect its origin without staging, committing, or pushing project files. Its major
  surface uses Kerf `List`'s compact centered page column and document inset. Its section
  rhythm uses the canonical 24 px step, with 16 px between the icon/message columns and
  8 px inside error and action groups (HS2-4Y6SM9).
- `ChangeEvidenceDialog` — **production built**: the actionable Code Review evidence
  summary opens a repository-style master/detail dialog: a Kerf `SplitView` whose Docs, Tests,
  Source, and Other views reuse `ListItem`, with the same `ListActionRow` file rows,
  middle-truncated paths, and Git-letter `Badge`s as Repository Status. Selecting a file opens its server-validated diff over the ticket's own commit
  runs, one difftool launch per run that changed it, never across another ticket's
  interleaved commits (HS2-F10Y9P). On compact devices it stacks the views above the files in one `Pane`
  (HS2-B2MD8Z). The dialog has a standalone interactive `/ux-demo` route (HS2-S7X4SB).
- `ListItem` — **demo built**: the shared icon, label, trailing-value, and full-row
  selection grid used by repository, view, and command actions. This keeps icons,
  labels, and interaction boundaries aligned across menu-like sidebar surfaces. Its
  canonical standalone demo route is `/ux-demo?component=list-item`.
- `ListHeader` — **demo built**: shared section-label alignment with ListItem icons,
  including an optional subtle count badge, trailing actions, popover-targeted actions,
  and whole-header disclosure variants. Notes uses the shared count slot instead of
  concatenating a bare number into its label (HS2-FYCAZC). Its canonical standalone
  demo route is `/ux-demo?component=list-header`.
- `ViewNavigation` — **demo built**: icon-bearing views, counts, attention, add-view
  action, and controlled selection through a Kerf `List` of `ListItem` rows. Saved views
  use `ListActionRow` for independent selection and More actions; counts use `Badge` and
  pending searches use `LoadingSpinner`. The section uses Kerf's 4px tight-cluster spacing
  while the shared rows remain gapless.
  - section heading and add-view action
  - `ViewNavigationItem` with icon, title, count, selection, and attention state
  - built-ins: Needs Review, Queue (active tickets), Backlog, Archive
  - user-defined views when custom-view support lands
- `CommandNavigation` — **demo built**: collapsible group of palette-colored,
  icon-bearing command actions with controlled running state. Kerf `List` owns group
  spacing, its nested `ListHeader` uses the extra-small label size beneath the default-sized
  Project Commands heading (HS2-0VTGQM), and `ListItem.busy` owns the running indicator. Colors are constrained
  to the exact shared HS1 custom-command palette, including contrast-aware neutral.
  Configured HS1 Lucide names are preserved (`send`, `file-text`, `arrow-left-right`,
  `soap-dispenser-droplet`, `circle-check-big`, `balloon`, `git-compare`,
  `git-compare-arrows`, `wand`, and `globe`) instead of being replaced by the command-kind
  fallback; missing or unsupported names still use the deterministic send/test/build fallback.
  - `CommandButton`
  - `CommandGroup` with collapsible heading
  - running, stopping, last-run, success, and failure states
- `DriveControl` — **production + demo built**: split workflow action with explicit
  tool and running semantics, preceded by the centered open/Up Next project summary.
  The primary side opens/reuses a dedicated drawer chat and runs `$hotsheet`; the arrow
  side opens `DriveOptionsMenu` for Default or plugin-discovered provider/model/effort.
  It is a Kerf `SplitButton` on the success fill that switches to the neutral fill while the
  workflow runs, inside an unstyled `data-component="drive-control"` wrapper, and the project
  summary caption is centered Kerf `Text` (HS2-TQDZET).
  - primary launch/resume action; duplicate activation is disabled while busy
  - active tool/connection state from the shared long-poll event stream
  - `DriveOptionsMenu` — **production + demo built**: hierarchical session override menu
    with one library-owned disclosure marker per parent, compact aligned semantic-icon child
    choices, and a single highlighted current provider/model/effort value
  - `AiToolSettings` — **production + demo built**: machine-local plugin-discovered defaults

- `AIConversation` — **production + demo built**: a project-scoped
  resizable bottom sheet opened from a compact MessageSquare action beside Drive, plus an embedded presentation
  for AI-chat tabs in `TerminalDrawer`. Project Chat prepares the default tool and opens an empty
  conversation without running `$hotsheet`; Drive uses a separate stable connection and explicitly
  starts that workflow in the drawer. It keeps the ticket workspace visible behind a bounded, vertically
  scrollable transcript rather than replacing the project route.
  - sheet size and focus: Kerf attaches the sheet to the bottom edge, centered at up to 768 px
    on wide windows and full-width on phones. It opens at 608 px of visible content height, with
    a 320 px minimum and a cap at the dynamic viewport less top safe area and an 8 px gutter;
    keyboard and bottom safe-area clearance keep content reachable. Its top-edge resize separator
    is focusable and announces current/min/max height. Dragging resizes it; Arrow Up/Down change
    height by 16 px, Page Up/Down by 64 px, and Home/End reach the current bounds. Height survives
    conversation re-renders while open and resets on reopen (HS2-3P2DE9).
  - header: tool identity, ready/working/message-count context with the conversation's totals
    inline (`2 messages • 39K tokens • $0.23`; absent, zero, or unpriced totals are omitted, and
    no separate usage pill remains; HS2-P415F0), and native Save/Stop buttons inside Kerf
    `ToolbarControlGroup`. The exported `AIConversationToolbar` renders a combined brain-icon,
    model and disclosure menu trigger with symmetric end padding; effort remains selectable in
    its menu (HS2-XWSXWD, HS2-PP5ZN7, HS2-Q800AX, HS2-KSBXXG) and
    Save/Stop in the dialog header's trailing zone and, for a drawer chat, in the
    `TerminalDrawer` tab toolbar's end zone (`TerminalDrawerChatTab.toolbar`) before Hide
    Terminal Drawer; the embedded presentation renders no title bar or settings row
    (HS2-DMH8MX, HS2-59F7WK). Save is disabled for empty or active transcripts; Stop appears only
    while the active connection advertises `interrupt`. The group owns button geometry
    and keyboard focus treatment. The dialog uses light-dismiss/Escape without a redundant
    close action. The demo exposes both presentations and exercises save/interruption
    through its deterministic state (HS2-WXVAF3).
  - short drawer chat: `availableHeight` (the drawer's measured content height) compacts the
    embedded floating form below 480 px: a one-line stuck banner and a 3-row draft (2 rows below
    320 px) (HS2-SZZGC6). The selection bar appears only while messages are selected
    (HS2-0T1TM5). The demo's Chat height setting shows the Short
    Drawer Chat variant beside the tall one.
  - session controls: a toolbar control (current model label and effort badge beside a
    `ToolbarControlGroup single nestedDropdown` PopupMenu trigger; the label hides at 640px and
    below) whose visibly labeled model and effort choices appear only for plugin-declared live-change
    capabilities and apply to subsequent turns; popup hide events stay scoped to
    the nested select and never dismiss the conversation surface; selecting a model revalidates effort and
    removes both the control and request field when that model declares no supported effort levels
    The model line composes Kerf `Row`, truncating `Text`, and `Badge` instead of styling its own label.
  - provider change (HS2-PRBGRB): when more than one provider is configured and the chat is writable, the
    same popup adds a Provider submenu listing the configured tools. Selecting a different provider opens a
    fresh session for it (providers keep separate opaque sessions) and re-seeds it with the prior transcript
    as one framed, read-only context turn ("…do not take any actions based on it yet — wait for my next
    message"), then continues live. No earlier turn is re-executed against the new provider; an empty chat
    switches provider without seeding
  - transcript: ordered, high-contrast user messages and one progressively appended assistant response per
    submitted turn; output chunks update that response in place, unknown additive events do
    not break it, and completed/failed/interrupted terminal state remains attached to the turn;
    messages are always keyboard- and pointer-selectable as an inclusive range, with visible
    selection state plus Copy and Clear actions that preserve ordinary text selection
  - working row: an icon plus specific live text (`Reviewing the project…`, `Responding…`,
    `Waiting for permission…`, or a bounded native-activity description), never a generic
    spinner without explanation. Until a thinking turn streams its first text, its assistant
    bubble holds a Kerf `LoadingSpinner` labeled "Awaiting response" instead of rendering as an
    empty pill, in both presentations (HS2-77KJKR). Kerf `Row`/`Text` render static progress;
    a `Badge` with the live spinner renders timed progress above the composer
  - activity: adjacent activity groups into one transparent, unframed Kerf `ContentItem`
    (matching the sidebar's activity notes) that switches to `frame="framed"` only while it lies
    between the first and last selected messages (`data-selected-range`; HS2-72GEX0). Each group
    is collapsed to its latest item by default (`data-expanded`); a click anywhere in it, or its
    native header disclosure button with `aria-expanded`, a count, and a chevron, toggles it.
    The state lives in `conversation-activity-disclosure.ts`, keyed by connection and the
    group's first activity id, so a new item while collapsed replaces the visible line
    (HS2-Y3SGH3). Kerf `ListHeader` owns the accessible toggle and item count, and Kerf `Row`
    aligns each summary with its feedback action; the ordered list keeps timeline semantics. The demo's
    Completed state orders the activity between its question and answer and keeps a real range
    selection so the outline can be exercised
  - permission requests: the existing `PermissionRequestCard` list presentation appears in
    transcript order for this connection and uses the same global decision handlers/history
  - composer: multiline free-form input plus an explicit Send action; Enter sends while
    Shift+Enter inserts a line break; sending is disabled for blank input and while the same
    connection is busy, with the reason exposed accessibly. Kerf `MessageComposer` (KF-S5EG5K) owns the
    raised frame, focus-within border, auto-growing borderless field, and action row, and
    `submitOnEnter` with `wireMessageComposers` owns Enter-to-send (IME, empty, and auto-repeat guards).
    No presentation shows an "Enter to send" hint; the field's `aria-keyshortcuts="Enter"` keeps
    the shortcut available to assistive technology (HS2-3VQSZD). Up/Down on the field's first/last
    line recall the conversation's sent messages through the `recallHistory` binding, preserving the
    draft (`clients/web/src/conversation-history.ts`, HS2-AJQKK0).
    The dialog floats it as a Kerf `DialogSurface` floating footer over a `fill-last` body
    (KF-913AT2, 8 px offset on handsets), so no `::part()` rules remain. Referenced files render
    as Kerf link `Chip`s in a labeled Kerf `List` (`href`, `download`, `tone="inherit"`, truncating;
    KF-H658D6) (HS2-94T958). Message usage and skipped-run labels compose Kerf `Row`/`Text`
  - selection: plain click selects one message, Cmd/Ctrl-click (Cmd on Apple platforms) toggles one,
    Shift-click extends from the anchor, and Shift or Cmd/Ctrl with Enter/Space do the same from the
    keyboard. Selections may be non-contiguous; Copy marks each skipped interior run
    (`clients/web/src/conversation-selection.ts`, HS2-WV88W3). The selectable timeline is a labeled
    Kerf `List selectionMode="multiple"` grid of `ContentItem selectionMode="multiple"` message rows.
    Interleaved activity and skipped dividers use non-selectable Kerf `ContentItem gridRow`
    rows. Kerf's roving tabindex gives message rows one Tab stop, and arrows skip the
    interleaved content (HS2-S9W63Q, KF-RAEXQ7). Right-clicking a message opens a Kerf
    context menu for Copy and Download. If the message is selected, both actions use the full
    current selection; otherwise they use only that message without changing the selection.
    Shift+F10 and the Context Menu key open the same menu for the focused row. Links, file
    controls, and selected text retain their native context menu. Opening or dismissing the
    message menu keeps the transcript at its current reading position: the transient menu
    precedes the transcript so the dialog's fill-last layout continues to size the scroller
    (HS2-BT9MD3). The selection bar also offers Download for touch use (HS2-YR405B).
  - save/reopen: the header Save action reuses the live transcript selection. If messages are selected,
    a compact `ConversationExportDialog` offers Entire conversation or the already-selected messages
    without presenting another picker; if nothing is selected it skips directly to the vertically
    stacked set of optional local summary/attachments/original-media
    contents and invokes the host `.hotsheet-chat` folder picker from Save; nested popup hide events do
    not close the wizard;
    dialog regions follow Kerf's canonical 24 px major, 16 px body, 8 px within-group, and
    4 px connected-label spacing relationships (HS2-4Y6SM9); existing
    destinations receive explicit collision handling; structured per-message file references render
    in both live/export transcripts and selected enabled assets retain bytes, MIME type, filename,
    stable id, and range scoping; `TerminalDrawer` can open a saved bundle
    read-only or resume its original session when the saved range ends at the conversation tail;
    a reopened non-contiguous selection renders a dashed, italic `N messages skipped` divider at
    each gap from the bundle's `skippedBefore` counts (`skippedBefore` prop; the demo's Saved
    scenario shows one; HS2-BZB93V)
  - read-only contexts: the same complete embedded component renders saved exports and live
    project-close previews. Live previews retain the real transcript/activity/usage/error
    projection, label why editing is unavailable, omit Save and composer actions, and use a
    stable preview identity while users switch between terminal and chat resources. The native
    project-close dialog composes shared `ListHeader`/`ListItem` resource navigation with 24px
    detail, 16px warning, 8px pane/action, and zero-gap connected-row spacing while retaining
    explicit live-preview geometry (HS2-4Y6SM9). The chat preview relies on the `embedded`
    presentation filling its container; the dialog never sizes `.ai-conversation` (HS2-29Q3XG)
  - state: Kerf owns per-connection transcript/draft/open state; the existing replay-safe
    WebSocket/long-poll stream is the only live update source, and no conversation timer
    issues network requests. Reopening a locally closed project reconciles eligible
    server-owned drawer chat connections back into tabs with their live provider, model,
    effort, actions, session, and busy state. Validated transcript/activity state remains
    attached to the stable connection id in device-local storage; an app or server restart
    pairs it with the newest durable provider session before restoring the chat tab
    (HS2-D34C2V, HS2-YHQCS2)
  - public demo states: empty/idle, composing, streaming output, waiting for permission,
    completed, failed, interrupted, and narrow layout; the production ProjectSidebar
    composition exercises open, send, streamed rerender, inline permission, stop, and close
  - each assistant turn ends with a compact usage line when the metrics projection reports
    tokens: input and output remain separately accessible, while the visible total stays
    glanceable. Cost is shown as an approximate USD value only when `cost_usd` exists; an
    unpriced event says “cost unavailable” rather than displaying `$0.00` or inventing precision.
    The visible token, cost, and model values use Kerf's quiet text tone in ordinary and
    selected bubbles, leaving the answer as the visual focus (HS2-ZKVW4P)
  - embedded drawer conversations shrink within the center column across wide-to-narrow viewport
    transitions; viewport roots use non-scrolling clipping so retained composer focus cannot pan
    the application and clip the header or transcript (HS2-KTW27J)
  - the dialog header carries a conversation-total disclosure derived only from those received
    usage events, never a parallel client counter or analytics poll
  - narratable normalized activity for the connection/session appears as a bounded “Activity”
    sequence alongside the transcript. The group carries one persistent, accessible
    “AI-generated summaries may contain errors” cue rather than repeating it on every row;
    row-specific feedback controls retain the originating tool identity. This app-specific
    disclosure/feedback adapter uses the canonical 8px group and 4px cluster rhythm while
    retaining explicit 32px feedback targets. Backtick-delimited
    commands render as wrapping monospace code, and long summaries stay inside the card. Raw
    native activity may drive the immediate working label, but it does not substitute for
    normalized activity entries in this sequence (HS2-4NYP8C, HS2-3NG164, HS2-0YES4Y)

### 2.3 `WorkspaceHeader` — feature floor

`WorkspaceControls` (`clients/web/src/components/workspace-controls.tsx`) is Toolbar zone
content: the view-mode, sort, and selection `ToolbarControlGroup`s are direct children, while
an app-owned flex slot keeps `TicketSearchField` beside the narrow-width overflow menu.
The application shell's header Toolbar and the demo's `WorkspaceHeader` Toolbar host those
controls; the workspace-grid rail places its groups directly (HS2-EZ1N7Z, HS2-NZK4KA).
`WorkspaceIdentity` is a real
`ToolbarText` for the leading zone. The non-rail groups (view switcher, sort, selection
actions, overflow menu) set Kerf's `visibility="yield-to-expanded-sibling"`: on a compact
(480px or less) toolbar they leave the row while the search is expanded and return when it
closes, so the field takes the row. The rail's view switcher fills its own row through Kerf's
`sizing="fill"`. The header asks `TicketSearchField` for `layout="inline"` and the rail for
`layout="row"`, so no stylesheet reads the field's rendered state or styles it from outside
(HS2-8FS5BJ, HS2-DAMHD1). Both wrappers are declared to Kerf's composition rule (`rendersAs`) in
`clients/web/kerf.components.json`. The mode selector composes Kerf
`SegmentedControl` inside `ToolbarControlGroup`, with
one accessible View mode group and native sequentially focusable buttons. Kerf owns
selection, hover, focus, and segment geometry. Hot Sheet supplies Lucide icons, the
content-sized notification badge (full count in the accessible label, 99+ visual cap),
and routes `data-segment-value` through the existing `set-view-mode` action; legacy
`data-view-mode` producers and the responsive overflow menu keep their contract.
`WorkspaceControls.presentation` defaults to `toolbar` (content-width pill); `rail`
explicitly provides equal-width rounded List/Notifications choices. `listOnly` removes
Columns from the ordinary toolbar and overflow for mobile. The WorkspaceHeader,
TerminalTicketRail, and ToolbarControlGroup demos exercise these compositions
(HS2-F29QAT). The connected WorkspaceHeader demo also uses the shared `PermissionInbox`
model with two local pending requests and an initial history entry. Notifications renders
`NotificationCenter`; its badge derives from the same pending snapshot. Allow, Always Allow
(where supported), and Deny move requests into history. Ignore dismisses prompt attention while
retaining the pending request, matching production. Reset notifications restores the fixture;
counts and decisions persist across List, Columns, Settings, and Notifications transitions
without network requests (HS2-Y70MJY).

- `WorkspaceHeader` — **demo built**: responsive project identity, compact
  all-Lucide Tahoe-style toolbar groups, animated inline expanding live search, a functional
  compact caret-free `PopupMenu` sort control whose radio rows carry simple direction arrows
  while its trigger uses a semantic field-and-direction icon and accessible label. The
  trigger hands its focus ring to the enclosing group (`focusRingOwner="group"`), so one
  outer-group ring uses a true pill radius even after the outline expands beyond the 44px
  group (HS2-M1DF1D). Reselecting the checked row, from this menu or the narrow More menu,
  toggles ascending/descending direction through one shared command (HS2-BV9PCH). Status follows workflow order, ascending
  priority runs from low through urgent, and list/column views remember independent sort
  settings. The demo connects those controls to its list/column/settings/notifications workspace. When its owning
  toolbar narrows, lower-priority utility and sort controls yield first; search and then the view
  switcher yield only at otherwise unusable widths. Every yielded action is relocated into a
  keyboard- and touch-operable overflow menu with the same selected and disabled state, including
  constrained sidebar/inspector shells and 200%-zoom-equivalent widths. Opening Search at the
  narrowest size temporarily gives the toolbar row to the focused field. Actions remain contained
  without clipping downward-opening popovers. The star applies Up Next to the current selection and the
  ellipsis opens the shared TicketRow menu without a duplicate Up Next entry; both are
  capability-aware and disabled with no selection. Settings disables sort, ticket actions,
  and search; global shell modes omit project controls.
- `Toolbar` — **demo built**: shared 56px-high leading/optional-center/trailing layout
  with consistent horizontal padding across the project sidebar, center column, and
  ticket inspector. Trailing content is edge-aligned; when center is omitted, leading
  content owns the flexible space and trailing controls remain pinned right. Its
  bottom divider is an explicit option rather than consumer CSS.
- `FloatingToolbar` — **demo built**: Kerf's accessible, forced-dark overlay toolbar for
  small control clusters that remain over scrolling content without entering the top layer.
  Hot Sheet uses its bottom-end variant for the collapsed terminal-drawer restore action and
  for zoom controls in both the workspace dashboard and drawer Project grid.
  `ToolbarControlGroup` children inherit the toolbar's dark color scheme with their default
  tone. Kerf beta.76's default neutral fill became translucent, so their app-owned anchor
  supplies the public `--kui-color-neutral-fill-normal` theme token from Hot Sheet's
  `--hs-floating-control-surface` alias to keep an opaque dark
  surface over light and transparent content in both page themes. The group's inverse
  `dark` tone would turn that already-dark scheme into a light surface (HS2-HW02QG,
  HS2-170JC3). The children own the control chrome; consumers own visibility,
  actions, and safe-area-adjusted positioning (HS2-W3GPHW).
- `ToolbarText` — **demo built**: vertically aligned large, default, and small toolbar
  identity text; project names use large and inspector ticket numbers use small.
- Page heading — **demo built**: current view identity below ProjectTabBar stays separate
  from project-level controls. A divider-free `Toolbar` holds extra-large `ToolbarText`
  with `headingLevel={1}` and the stable page-title id; view actions stay in its trailing
  zone. Dialog titles instead retain their host naming relationships without adding a
  document heading landmark.
- `ToolbarControlGroup` — **demo built**: shared equal-height rounded-border container for toolbar
  buttons, segmented choices, and popup triggers; child controls do not draw their
  own borders or divider lines. A single control highlights the whole group on
  hover; ordinary controls are native buttons with the package-owned 40px circular
  hover/focus geometry. Web Awesome buttons are reserved for package-specific features
  such as popup triggers. Slotted Lucide icons share explicit sizing, block layout, and
  vertical centering across native and Web Awesome buttons. Its borderless appearance
  keeps identical 44px group geometry and 40px button highlights while omitting the idle border
  and background; sidebar visibility and inspector ticket-action groups use it. Its
  orthogonal dark tone provides a shared inverse surface, exact `#353536` border, icon, and hover palette
  for overlay toolbars. Opt-in push buttons retain native `aria-pressed` semantics while
  giving a pressed single-button group the shared dark background, matching border, and
  inverse icon treatment. The demo covers resting and pressed push controls plus dark groups.

These generic primitives, plus `LucideIcon`, `ListItem`, `ListHeader`, `TabBarItem`,
`ResizableRegion`, `Select`, `StateBanner`, `EmptyState`, `LoadingSpinner`, `Toolbar`,
and `ValueTable` use direct explicit-subpath imports from `@kerfjs/ui`. Hot Sheet keeps
only product compositions that translate domain state or actions into that shared anatomy;
it does not carry local renderer wrappers for the package primitives.
Hot Sheet pins `kerfjs`, `@kerfjs/ui`, and `eslint-plugin-kerfjs` together at
5.0.0-beta.58 and treats the strengthened declaration unions introduced in beta.22 as
integration requirements: Select adapters
choose one accessible-name branch, while ListHeader compositions choose a complete
passive or action branch. This keeps disabled/read-only surfaces semantically passive
rather than emitting incomplete hidden actions. The production shell and UX catalog also
adopt the package-owned `wireSearchFields.onEdit` path so beta 22 remains the sole
owner of editor normalization before the controlled query state rerenders (HS2-HJ585K).

- `ProjectHeading`
- `ViewModeSwitcher` — **built for list, columns, notifications, and project settings**
  with accessible pressed state. The notifications mode projects its pending count in
  the shared warning color and `3xs` typography tokens; its content-sized pill uses
  balanced vertical and horizontal padding instead of a forced height. The full `WorkspaceHeader`
  forwards and demonstrates that state. Settings replaces ticket content while active
  rather than opening a transient popover; later dashboard/analytics modes join the control.
- `SortControl` — shared compact `Select` with aligned option labels and an ascending or
  descending Lucide arrow on the current field; activating the current option again
  reverses its direction.
- `SavedOrCommandMenu`
- `SearchButton` and `SearchField` expansion — the magnifier button is replaced by
  an animated, wider field carrying the same icon and automatic focus. An empty
  field collapses on blur; a non-empty query remains expanded. Focus is drawn by
  the outer control group so the ring is never clipped by the animated field.

### 2.4 `ProjectTabBar` — feature floor, demo built

- `ProjectTab` — **demo built**: macOS Tahoe-inspired pill presentation owned by the
  component itself, with selected, remote/local, busy, disconnected, attention,
  closable, fixed, Up Next count, and active-ticket states. Every tab selector
  participates in sequential Tab order;
  arrow/Home/End keyboard navigation remains available within a composed tablist, and
  Delete/Backspace closes a focused closeable tab. Fine-pointer devices reveal close affordances on hover or
  keyboard focus; touch-oriented devices retain the visible close control. Local tabs
  omit the redundant folder/branch icon, while remote tabs retain their cloud marker.
  Keyboard focus on the tab-selection action outlines the complete compound pill,
  including its leading close affordance, rather than bisecting the pill at that action's edge;
  focusing Close retains a separate compact focus indicator for that independent action.
  The close affordance is a compact, highlight-free leading control with balanced
  trailing space
  so the tab identity remains visually centered. When that trailing balance slot is
  empty, it subtracts the selector's existing item gap instead of counting that gap a
  second time; transient trailing indicators such as
  busy, offline, attention, and ticket-work state occupy that reserved balance space.
  Ticket-work state derives from each open project's already-cached ticket rows without
  adding requests: a yellow circle is absent at zero, shows 1–99, caps visible overflow
  at `99+`, and changes to a rotating yellow half-speed activity ring for any live claim.
  It has one yellow segment per simultaneous active claim, capped at 8 drawn segments for
  legibility (HS2-7XHZY1), while its center label always
  shows the Up Next count (reading `0` when work is active but nothing is queued); the
  ring segments are the only active-count axis (HS2-3TGYER). The accessible label continues
  reporting both uncapped axes.
  Each project's replay-safe live-update connection authoritatively replaces that
  cache after ticket/claim events while the tab is inactive. Refresh coordination coalesces
  repeated work without dropping distinct projects, defers rendering while an open select
  owns focus, and preserves cache-first project switching.
  It can coexist with a permission notification. Busy uses a full-ring CSS spinner: its statically
  centered wrapper never transforms, and the ring alone rotates around its center.
  This avoids both transform-composition drift and the perceptual wobble of rotating
  an incomplete Lucide arc; browser coverage samples its center across animation frames.
- `ProjectTabBar` presentation props (HS2-DR549A):
  - `surface`: `lowered` by default, or `default` to share the surface of a column it heads.
  - `divider`: draws the bottom rule (default `true`).

  The demo shows the standalone strip and the shell-column variant (`surface="default"`,
  `divider={false}`). On desktop project views, Add project stays beside the last tab (TabBar's
  adjacent trailing placement) and the workspace action sits in TabBar's far-edge `end` zone
  (KF-A59SC4, HS2-T44PFW). In Workspace grid and Stats, Add project takes TabBar's separate trailing
  placement at the far edge, removing the empty strip after the last control (HS2-0KSBW7). The strip
  needs no trailing-flex token, growing group, or auto margin. When the tabs overflow they shrink and
  scroll while + and the action stay visible.

  Every zone holds catalog-accepted content, written as literal JSX so Kerf's `KUI-L202`
  composition rule checks each placement (HS2-PNCDAE):

  | Zone       | Content                                                                                                                                                                     |
  | ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
  | `leading`  | `ProjectDashboardModes`: a borderless, compact `ToolbarControlGroup` of native pressed icon buttons (raised brand selection)                                                |
  | `trailing` | `AddProjectAction`: one native icon button in a single borderless, compact `ToolbarControlGroup`                                                                            |
  | `end`      | `TicketViewAction`: renders `QuickTicketLauncher` (a brand Kerf `Button` pill, `size="compact"` for compact headings) or `EmptyTrashAction` (outlined danger Kerf `Button`) |
  - The strip owns no control chrome. Those components live in `project-strip-actions.tsx`,
    `add-project-action.tsx`, `ticket-view-action.tsx`, `quick-ticket-launcher.tsx` and
    `empty-trash-action.tsx` (one component per module, HS2-MYCPKZ), and `kerf.components.json` declares them
    `rendersAs` `@kerfjs/ui:toolbar-control-group` or `@kerfjs/ui:button`.
  - `workspaceAction` and AppShell's `projectTabAction` are a `TicketViewActionSpec`
    (`{ kind: 'new-ticket' }` or `{ kind: 'empty-trash' }`), not markup. The demo shows both.
  - The phone strip is a Kerf `Toolbar` whose `leading` zone holds the modes, the project `Select`
    (in a single borderless group), and Add project.
  - The launcher keeps its drop-target data attributes on an app-owned shell. The shell draws
    drag-over feedback; Kerf Button owns the action's size, fill, hover, and focus.
  - Heading `Toolbar`s (the workspace page heading, the phone view header, and the terminal ticket
    rail) render the same spec as literal `<TicketViewAction>` JSX in their `trailing` zone. Kerf
    Toolbar accepts the standalone Kerf Button there (`KF-9N7K8S`, `KF-S4ZPRG`, HS2-F4P7ZA).
    The rail's `action` prop is a `TicketViewActionSpec` too. The composition extension declares
    `TicketViewAction` `rendersAs @kerfjs/ui:button`, so
    the doctor's `KUI-L202` checks all three placements (a probe moving it to `leading` fails,
    HS2-CJC0MX).

  Each `ProjectTab` sets Kerf's attention-color token
  on its own TabBarItem root (`[data-tab-kind='project']`). It keeps Kerf's own drop-target treatment.

- `ProjectTabContextMenu` — **built** with Lucide icons for Close Tab, Close Other
  Tabs, Close Tabs to the Right, and Close All Tabs.
- `AddProjectButton` — **production + demo built** with controlled insertion and selection;
  production invokes the host-native folder chooser immediately.
- `ProjectPicker` — **production built** as the native chooser boundary; a selected
  checkout opens directly, with ticket-source setup shown only when the project reports
  no configured source.
- `TabOverflowMenu` — removed from the current design; the project strip itself is
  horizontally scrollable and does not duplicate projects in a secondary menu.
- `TerminalDashboardButton` and `CrossProjectStatsButton` — **shell navigation built**
  with controlled selected state. Their full dashboard surfaces remain tracked by
  HS2-2ZCN7K and HS2-38RJMK respectively.

Global dashboard modes precede project tabs. Add follows the project strip when there is
no ticket-view action; on desktop project views, Add and the current view action occupy the
far trailing edge together. Tabs
represent server/project connections rather than embedded stores. The strip uses
Kerf's 4px tight-cluster rhythm around and between controls, with an 8px outer
inline inset, while retaining its fixed 60px geometry. The component must tolerate
two tabs that expose the same store through different checkouts or
servers. The tab strip scrolls horizontally without truncating identities (every TabBar strip —
project tabs, terminal drawer, and inspector — clamps vertical scrolling, HS2-QG4K9W); the overflow
strip provides direct access to tabs outside the current viewport and reserves enough inset
for the complete selected shadow and keyboard focus ring at both ends. Project tabs support
same-strip pointer drag reordering. Terminal and AI-chat tabs share one project-scoped
device-local order and can drag across kinds or move with Alt+Shift+Left/Right; closing the
selected drawer tab transfers focus to the nearest live mixed-kind neighbor. Project and
drawer order persist across reloads. Opening the drawer focuses the selected terminal or
writable AI-chat composer by default; clicking a live drawer tab likewise transfers keyboard
focus into its terminal/chat input while yielding to any newer explicit focus action. The Add action remains
vertically centered with the pills.

In desktop project mode the hierarchy is Toolbar(compact current-view heading +
WorkspaceControls) → ProjectTabBar(current view action at the trailing edge) → connection
banner → workspace. The redundant project-name heading and separate large PageHeader are
absent. Global modes retain their established main-toolbar titles, while mobile retains
its project Select and separate view Select/action row. TicketInspector is a root trailing region spanning the shell's
full height and uses the same animated slide/collapse contract as the project sidebar;
its panel-right control replaces a generic close glyph. Inspector tab
icons never shrink, and compact inspectors switch to icon-only labels.

The HS1 conversion prompt and persistent migration/cleanup notices use the canonical
24 px major-region, 16 px icon/column, 8 px field/action, and 4 px connected-copy
rhythm. Both notices compose Kerf's shared `StateBanner` with polite status semantics
and info/success tones. Their surfaces use 8 px block by 16 px inline padding, and
their compact actions retain the established 28.8 px minimum height with 8 px inline
padding. The cleanup notice passes one app-owned Dismiss/Delete action group to the
primitive's single action slot, preserving responsive wrapping without duplicating the
shared banner anatomy.

The workspace update notice uses the same banner slot for a newer web bundle or an
incompatible server protocol (HS2-WY8QZX). The protocol message names the selected
project's server and asks the person to rebuild and restart Hot Sheet on that machine.

## 3. Ticket workspace

### 3.1 `Workspace` — feature floor

Routes the selected project and view to one major content surface while retaining
selection where sensible.

The shell's focusable work-area wrapper owns ticket clipboard shortcuts for its list and
column presentations. Its `:focus-within` outline is continuous around the composer and
scrolling workspace instead of outlining an individual row. Clicking or selecting text
outside the work area releases shortcut ownership; selected text and editable descendants
always retain native clipboard behavior.

- `ListWorkspace`
- `ColumnWorkspace`
- `SearchResultsWorkspace`
- built: shared custom views created and edited with the standard tokenized query input and
  selected from either the project sidebar or terminal ticket rail; project-sidebar rows keep
  management controls behind a shared ellipsis/right-click menu, preserve stable identity while
  editing the name and query, and return a deleted active view to Queue after confirmation
- `TerminalDashboard` and `StatsDashboard` (see §§6.3 and 9)
- `WorkspaceState` — loading skeleton, empty state, error/retry, offline snapshot,
  unsupported view, and no-project onboarding

### 3.2 `ListWorkspace` — feature floor and current wireframe focus

- `ViewHeading`
- `QuickTicketComposer` — **demo built**: compact launcher expands to title/category,
  an adjacent Up Next star, a one-line vertically resizable Details field, provider
  destination, required-title validation, create, and cancel states; creation
  inserts a selected mock ticket into the shared collection. The collapsed launcher and
  expanded form are attachment drop targets. Dropped or browsed files are safety-screened,
  shown as removable pending evidence, cleared on cancellation, and uploaded after the
  ticket is created when the selected provider supports both operations. Category choices use
  the shared colored/iconic picker in both its selected and menu presentations;
  the star sends explicit Up Next placement and takes precedence over Backlog-view creation,
  and is disabled, unpressed, with its reason for a source without Up Next (HS2-Y32T8A);
  created mock tickets derive their category icon/color from that same choice model.
  The provider destination is plain "Creating in" text for one writable source and a compact
  Kerf source `Select` for several (HS2-NZMJBJ); the demo settings switch between the two
  variants, and the demo remembers the last source it created in, preselecting it next time.
  A warning-toned `StateBanner` at the top names the selected and default sources whenever
  a non-default destination is active, including a remembered destination (HS2-FXN0EZ).
  The demo's GitHub issues source reports no attachment support, so files browsed in while
  Hot Sheet git is selected stay listed but block Create, with an explanation and a
  **Remove all** header action, until they are removed or the user switches back
  (HS2-8HHHK3).
  Textual Cancel intentionally has no redundant icon. Production and catalog keep one
  controlled Web Awesome dialog host mounted, call `show()` while the live launcher owns
  focus, and let native modality confine Tab/Shift-Tab, order nested-control Escape, inert
  the background, and restore the trigger after completed hide. The backdrop is not a
  dismissal action; application state owns validation, drafts, create-in-flight veto,
  disposal, and the successful create destination. The app-specific evidence staging rows
  remain custom because they are form state rather than pane navigation; category selection
  continues to use Kerf `Select`. The catalog schedules `show()` only
  after expanded content has committed, and keyboard interactions outside the composer
  begin only after its native hide lifecycle completes.
  - compact “New ticket…” entry
  - expands to the minimum useful creation fields
  - respects the selected ticket provider and its capabilities
- `TicketList` — **demo built**: composes the production `TicketRow` at
  comfortable list width with platform-style replacement, Command/Ctrl toggle, Shift
  range, arrow-key range extension, and Select All semantics and no parallel row
  markup; it fills the width supplied by its host (which owns the standard workspace
  margins), and the list shell and its first/last rows share rounded outer corners. The list never
  styles its rows: it passes each healthy and corrupt row a `listEdge` (`start`, `end`, or `only`)
  prop, and the row rounds its own matching corners. A Kerf `List` supplies the zero-gap row
  stack inside the app-owned selection listbox. The row also owns the overlap of
  adjacent selected list rows (HS2-4APEJP)
  - composes the shared `TicketEmptyState` when no healthy or corrupt row exists,
    with distinct new-project, empty-view, searching, and no-match language
  - later data integration: virtualization for exceptionally large result sets
  - incremental paging and live insertion/reordering
  - `TicketListSection` where grouping is active
  - `TicketRowDivider`
- `TicketRow` — **demo built**: a shared, horizontally responsive ticket-summary
  boundary for list and narrow column use. Kerf `SummaryRow` owns the flat, separator-led
  list surface and the rounded board card, including hover, focus, selection, the state rail,
  and responsive insets. Its primary line treats the ticket number and title as one normal
  inline formatting flow, with a two-line limit in lists and four lines in board columns.
  A list row 260px wide or narrower allows three lines, since its number, priority, and
  timestamp can fill the first two (Kerf `titleLines={ default, narrow }`, KF-WC3YC4,
  HS2-W5GA81).
  List rows and board cards render the same internal layout (HS2-J5ZESX): neither uses
  a leading slot, so wrapped title lines and metadata start at the row's content edge, and
  a reduced category icon sits inline immediately before and vertically centered against
  the slug's first line. A compact identifier wrapper groups the category icon, optional
  source mark, and ticket number in that order. Only Kerf's outer surface (flat row or
  rounded card) and its default title line budget differ, plus the list-only status badge
  and completed-row dimming. The remaining flow is ordered
  slug → priority → title so bounded priority remains visible before an arbitrarily
  long title (the slug is a stable-width inline block). Kerf's trailing metadata places
  updated time at the end of the title line, allowing later lines to use the space beneath it.
  GitHub Issues show only `#number` in this local context; their source mark supplies the
  provider context, while row identity and accessibility retain the canonical `owner/repo#number` slug.
  A non-GitHub source keeps its full ticket number.
  A quieter, vertically
  centered secondary flow holds the persistent independently operable outline/filled
  Up Next star, status, short owner name, and all tags; it wraps without hiding or
  collapsing metadata at narrow widths. A source without the `up_next` capability keeps
  the star mounted but disabled with its reason as the tooltip (`upNextDisabledReason`,
  demo setting "Provider Without Up Next", HS2-Y32T8A). A completed or verified ticket with a derived
  `latest_confidence` adds the compact `ConfidenceBadge` pill (gauge icon + percentage,
  band-tinted) just before its tags in both list rows and board cards (HS2-A0Q6G6).
  Any other status never shows a score, even when the wire still carries one. The
  labeled "Confidence NN%" form stays in the inspector/reader header. It also includes blue selection, keyboard
  selection, and one shared right-click context menu. Plainly reactivating the one
  already-selected, fully loaded row is inert, including while an inspector editor owns
  focus; modifier selection and double-click reader opening remain active. The real TicketList and TicketBoard
  compositions wire that same menu to reader, direct icon-rich category/priority/status
  submenus with bulk assignment, lifecycle-eligible Up Next, duplication, archive, and
  delete handlers; the demo only substitutes deterministic effects. A single completed
  selection prepends `Verified` and `Not Working…`; completed and verified selections
  never expose Up Next.
  The left rail is reserved for special-state attention in HS1 precedence order:
  needs review (Kerf pop purple), blocked (neutral gray), then Up Next (warning yellow). Up Next also uses
  the familiar yellow Lucide star with an accessible add/remove name. Blocked tickets
  additionally show a compact `Blocked` pill immediately after their status. A live,
  non-expired worker claim adds an activity indicator immediately after the status badge;
  started-but-unclaimed and previously claimed tickets do not show it.
  When that live claim carries an ETA (HS2-XQMDQB), the agent name is followed by a compact
  estimate: a brand-blue Kerf ProgressRing replaces the spinner in its 16px slot,
  showing the elapsed share of the time from the claim's start (`claim_started_at`) to its ETA.
  The time label remains after the agent name: `~45m left` (`<1m`, `~1h 20m`, `~3d` forms).
  Once the ETA passes, the ring gives way to `Soon`, with the activity spinner as the
  indeterminate cue, until the worker re-estimates or the claim ends. Both states carry a
  title with the absolute time. The countdown re-renders from a local timer (at most every 30
  seconds, and just after the nearest ETA) that never makes network requests. The demo's
  **Claim ETA** setting exposes the none, on-track, and past-estimate variants. The worker
  label is visually clipped at a maximum width of `24ch` in list and column rows; the
  full identity remains in its accessible name and hover title (HS2-3H4Y31).
  In an `initial_testing` or `final_testing` phase with a store estimate (HS2-YDGM04), the
  shared `PhaseEstimate` (`components/phase-estimate.tsx`: Lucide `timer` icon plus quiet
  compact text) follows the phase chip in list rows and column cards with `~6m left`, or
  `Soon` once the phase passes its typical duration; its title states the typical duration.
  The detail status line shows the same component after the status trigger. It shares the
  claim ETA's local render tick. The demo's **Testing phase estimate** setting exposes the
  none, on-track, and overrun variants (visible with a testing Started phase).
  - category/type icon and color use a serializable Lucide name plus the HS1 custom
    command palette; a configured icon replaces category text and appears before the title.
    Neutral retains its pale fill swatch but uses a darker, still-lighter-than-gray icon
    stroke for visibility. Without an icon, the same color applies to a fixed-width,
    three-letter uppercase category abbreviation (`BUG`, `FEA`, `TSK`, etc.); icon
    and label variants occupy the same 2rem column so ticket text always aligns
  - slug/native ticket identifier
  - title
  - up-next/star toggle
  - tag chips
  - priority uses a directional Lucide scale immediately after the slug: double-up
    red, up orange, neutral minus gray, and down blue
  - assignee, active tool, or connection indicator
  - relative updated time
  - selected, unread, claimed, blocked, busy, review-needed, and provider states
  - production mutations behind row context-menu actions and drag affordance

### 3.3 `ColumnWorkspace` — feature floor

- `TicketBoard` — **demo built**: status columns stretch equally to fill
  available width down to a 250px minimum, share TicketList's multi-selection contract
  across columns, then the workspace scrolls horizontally
  edge-to-edge between its sidebar separators and reaches the workspace bottom, with
  uniform 8px outer and inter-column gutters plus 16px breathing room inside the bottom of each
  independently scrolling ticket region. The
  board has no extra framing and
  whose title and count provide sufficient grouping without an additional visual
  container around either the board or each column. Each column composes production
  flat, elevation-free, idle-borderless `TicketRow` at narrow width. The deterministic demo carries enough live tickets to
  overflow all columns; each ticket region scrolls independently while its heading and
  count remain fixed. A hosting workspace may add its own surrounding surface when
  appropriate. If the whole board is empty, it retains the column headings and places
  one shared `TicketEmptyState` across the board body; individual empty columns remain
  blank when other columns contain tickets.
  Kerf `ColumnTrack` owns the horizontal scrolling and equal-width column geometry inside
  the app-owned board selection listbox; the board keeps its shared empty-state overlay.
  Its `layout` variant is `grid` (default, described above) or `paged` (HS2-ZYJMDP): each column
  is the board's visible width minus 24px so the next column peeks in, and mandatory horizontal
  scroll snapping settles a released scroll or swipe on the nearest column start with a smooth
  animated scroll (instant under `prefers-reduced-motion`). Trailing room lets the last column rest
  at the same 8px inset. Kerf `ColumnTrack` supplies the snap targets and reduced-motion
  behavior (HS2-4APEJP, HS2-J62968). The
  production app uses `paged` below the mobile breakpoint; the demo
  shows both variants. Changing `layout` remounts the board, so a paged scroll offset never leaves
  the grid mid-column.
- `TicketBoardColumn` — **demo built**: owns one heading, count derived from its ticket
  collection, fixed header, independently scrolling ticket region, visible scroll
  affordance, and a full-width heading control that selects every ticket in that column.
  The header, ticket gutter, row rhythm, and progressive-loading state use Kerf's 8px
  within-group spacing; the scrolling region retains 16px of bottom breathing room.
  Its semantic `h2` resets inherited browser heading typography and the selectable
  control has an explicit compact 2rem height, so native heading metrics cannot expand
  the board's header track.
  It also has a standalone demo that preserves the 250px production minimum and shared
  responsive `TicketRow` composition. Loading and mutation-error variants are tracked
  by HS2-0W67Y6; an empty column intentionally retains only its heading and count.
- The real Queue board uses `Not Started`, `Started`, `Completed`, and `Verified`
  columns. A per-project setting can hide `Verified`, merging those tickets into
  `Completed`. Backlog and Archive views each use one eponymous column because the
  selected view already supplies their grouping. An active search retains that selected
  view's column set because its server request is scoped to the same collection.
- There is no separate `TicketCard`: narrow board columns activate `TicketRow`'s
  container-query card presentation while preserving identical markup and actions
- keyboard and pointer movement between columns
- explicit mutation preview/error handling when a provider lacks the target field

- `WorkerColumns` (HS2-E9SR7R) — **production and demo built**: composes the
  same `TicketRow` summary within Kerf `ColumnTrack`. The integrator precedes
  worker columns; each card reports observed availability, and grouped tickets
  distinguish offered, working, planned, handoff, integration, and remote CI.
  Source-qualified row identity drives inspector activation. A coverage banner
  and unknown state prevent incomplete provider observations from looking empty.
  The AI Work Focus specimens at wide and phone sizes use a source-qualified
  `StateBanner` for the confirmed milestones and excluded queue count (HS2-6HP49D).
  The existing Milestone Settings pane uses `List`, `ListHeader`, controlled multiple
  `Select`, `StateBanner` and `Button` for the shared focus draft, application and recovery.
  The shared control is independent of the milestone cards' personal pins and order.
  The Starving Tickets specimens at wide and phone sizes show the real per-source
  warning `StateBanner` with each ready ticket's age (HS2-JXQJKR).
  The Coverage Gaps specimen includes the separate **GitHub Up Next** preview
  (HS2-53Q87P). Its source selector and list use Kerf Select, Disclosure, and List.

Comprehensive platform-aware keyboard shortcuts are planned in HS2-KTHGVE. They must
follow macOS conventions on Apple platforms and standard web/OS conventions elsewhere,
remain discoverable, avoid editable-field conflicts, and receive unit plus browser
coverage.

### 3.4 Search and filtering — feature floor

WorkspaceHeader and the workspace-grid ticket rail project selection into native
Up Next and More actions buttons. The Up Next icon is an empty full-outline star
when none are queued, a yellow half-filled full-outline star for a mixed selection,
and a yellow filled star when all are queued. All three states are one glyph with a fill
level (HS2-YVH2JT): every state draws the same outline in the toolbar's unselected control
color (`--kui-toolbar-control-color`, with Kerf's per-button `data-selected-chrome="none"` keeping
the pressed button's selected color from tinting it), and
a yellow solid fill sits beneath that outline, whole or clipped to the left half. Its `aria-pressed` value is respectively
`false`, `mixed`, or `true`; selection does not add a persistent background behind
the star. Hover and keyboard focus retain the canonical circular button treatment.
The narrow overflow action presents the same icon state and names the selection state
for assistive technology. Clicking none/mixed adds all eligible selected tickets;
clicking all removes them. Empty selections, Completed/Verified and other ineligible
statuses, and providers without update capability remain disabled (HS2-WP15AF).
The connected header and rail demos derive this state from the selected fixture tickets
and exercise the same selection replacement and none/mixed/all toggle transitions.

The inline search and active-filter surface is built under HS2-383D6K; the later custom
query-builder/editor is tracked separately by HS2-G7FWSS. Advanced constraints belong in
the ordinary toolbar search rather than a separate launcher and dialog. The earlier
`GlobalSearchOverlay` composition and its overlay-only scope, result-row, filter suggestion,
and saved-view handoff components were removed: they duplicated this simpler primary flow
without a clear place in the product.

The editor chrome itself is now kerf UI's `SearchField` + `wireSearchFields`
(HS2-88P90P), not a hand-rolled contenteditable. Kerf renders the editor, atomic chips
(`data-component="search-field-token"`, `data-token-value`), leading icon, clear, and
`role="searchbox"`, and its wire helper owns Enter-submit, caret preservation across
controlled token deletion, and the opt-in adjacent-chip keyboard (Backspace/Delete removes
the neighbouring chip; ArrowRight steps past a trailing chip). The app keeps ownership of the
token model (`clients/web/src/inline-search.ts`, adapted to kerf via `toTokenSearchToken`
keyed on each token's canonical `raw`), the whitespace-commit input
gating (reported by the helper's `onEdit` callback), the suggestions/date/help popovers
(marked `data-search-field-keep-open`), and the
persisted `searchOpen` signal. The workspace field enables Kerf's managed collapsible mode
and adopts that signal, so Kerf owns its canonical magnifier trigger, reveal/focus transfer,
empty-field blur collapse, and Escape collapse while the app's responsive header continues
to read the same state. Hot Sheet also treats whitespace-only input as empty on focus
handoff: it clears those characters and collapses after an outside click or keyboard
focus move, while a query containing non-whitespace text or a filter chip stays open.

Every ticket-search surface composes the app-owned **`TicketSearchField`**
(`clients/web/src/components/ticket-search-field.tsx`, HS2-N5G6JS): Kerf's grouped
`SearchField` inside a `content="search"` `ToolbarControlGroup`, driven by a Kerf-managed
`SearchFieldModel` (HS2-5JXBQY), plus the Hot Sheet helper surfaces that used to live only in the
workspace header — the lifecycle date/time helper derived from the query's trailing filter and
the syntax-help button and popover. The model comes from `createTicketSearchModel`
(`clients/web/src/ticket-search-model.ts`): its rules express the whole grammar (`tag`, `is`,
`has`, `attachment`, and the twelve hyphenated lifecycle date filters), every rule parses through
the app's own `tokenFromRaw`, the `tag` rule's `suggest(input, state)` serves the in-place
completion from the project's tags minus the chips already committed (capped at eight), and the
documented relative syntax `updated-after:4h ago` is quoted (`updated-after:"4h ago"`, the chip's
canonical value) before Kerf's whitespace-delimited grammar sees it. Kerf owns parsing, chips,
the anchored suggestion popover rows (in flow before beta.63; beta.64 adopted) (`kui-search-field__suggestion`, inside the field itself), chip
edit/remove, clear, Enter, and the keyboard; the app projects `model.state` into its
`searchQuery`/`searchTokens` signals (`inlineSearchTokens`) and reseeds the editor through
`model.replace` (`replaceTicketSearch` for a restored session or a seeded saved-view query). The
app keeps pointer selection of a tag suggestion from moving focus off the editor while the
clicked button disappears, including inside a WebKit native dialog (HS2-1Z6V01). The
workspace toolbar, the workspace-grid ticket rail, and the saved-view dialog's non-collapsible
query field all render this one component with their own model, so the helpers cannot drift
apart or be forgotten on a new surface. Its rendered group carries the root class
`ticket-search-field`. A consumer picks the toolbar sizing policy with the `layout` prop and
never styles the field from its own stylesheet (HS2-8FS5BJ). Each policy is a set of Kerf
`ToolbarControlGroup` props (HS2-DAMHD1):

- `layout="inline"` (default) keeps Kerf's own collapsed and expanded widths and hides the
  collapsed search icon at toolbar widths of 224px or less through Kerf's
  `visibility="hide-collapsed-tiny"`. An expanded field remains visible.
- `layout="grow"` is the generic toolbar policy (`sizing="grow"`, `HS2-AEK8GK`). The open field
  grows into the free room on its row from Kerf's 19rem basis, which stays its floor in the
  header's content-sized trailing zone (`KF-K4VBTS`, Kerf 5.0.0-beta.70). That keeps the view,
  sort, and utility groups beside it, so a wide header stays one 60px row with the search open.
  It takes the whole row on a compact toolbar, and its collapsed icon leaves toolbars of 224px or
  less (`visibility="hide-collapsed-tiny"`).
- The workspace header uses `layout="inline"` (`HS2-NZK4KA`), allowing the expanded field
  to fill the space beside the other controls. The toolbar stays on one row and measures the
  rendered project name and controls; the selection, sort, view, then title yield as space
  runs out. More appears when controls yield and exposes the same Up Next action.
- `layout="row"` is the narrow-rail policy (`sizing="fill"`, `placement="end"`). The collapsed
  icon sits at its stacked row's trailing edge, and the open field fills a row of its own,
  entering from the row above with Kerf's reduced-motion-aware motion.

No layout adjusts the Kerf group from `ticket-search-field.css`; the former generic app
grow-floor rule and its `--grow`/`--open` root modifiers were removed with `HS2-AEK8GK`.
Every layout sets Kerf
`expandedOverflow="visible"` (HS2-PV2AG1, KF-M8SV15), so the expanded search lets the app-owned
date and syntax-help surfaces extend below its group while the collapsed animation stays clipped.
The app styles the surfaces themselves, narrowing their floating width to 19rem below a 480px
viewport and anchoring them to the search group's start edge so the help and date panels remain
inside a phone screen (HS2-MFADY0). Long help examples
wrap, the help panel scrolls within the phone viewport, and the date helper puts Apply on its own row.
No height, position, or
overflow override remains on the Kerf group.

Both presentations share one quieter chip tint (`--wa-color-brand-fill-quiet`): it is set on the
`ticket-search-field__query` hook that Kerf renders on the root of the grouped field and of the
form field alike. Kerf resolves its token defaults at their use sites, so the bare hook applies
(`KF-5G8WJ0`, `HS2-RXHZVR`). Every action it renders uses
one generic name (`edit-ticket-search-token`, `remove-ticket-search-token`,
`clear-ticket-search`, `toggle-ticket-search-help`, `apply-ticket-search-date`); the shared
`wireTicketSearchFields` helper (`clients/web/src/interactions/ticket-search-field.ts`) resolves
the owning field through its `data-search-field-id` and routes each callback by that id. It is
wired before `wireSearchFields({ models })`, so the chip edit/remove callbacks can read a
chip's position and restore the caret a frame after Kerf has rebuilt the editor; the date helper
commits through `model.commit` for the active prefix; Enter inside the date helper applies the
date instead of submitting an enclosing form. Every path to a lifecycle date chip — the date
helper, a typed filter, a restored query, and the model rule — labels it through
`searchDateLabel`, so a local `YYYY-MM-DD[THH:MM]` value reads in the machine locale's short
date (and time) format (`created after 9/1/26, 11:05 AM`) while relative, zoned, and
locale-typed values keep the text as written (HS2-074E0P). The helper uses labeled native
date and time inputs with a visible focus ring (HS2-GEFM29). Kerf beta.110 `TextField` now
supports `date` but still lacks `time`; date-field adoption belongs to HS2-CQ1TZN.
Kerf (5.0.0-beta.64, `KF-Q2G9QS`)
restores the caret itself after a model-mode Backspace/Delete beside a chip and after a model
field's clear, so the app no longer snapshots chip offsets or refocuses a cleared field
(HS2-45F8WW). Syntax-help examples are Kerf action Chips (`insert-ticket-search-syntax`, the
example in `data-item-id`); the shared `insertSearchSyntax` helper appends and commits it through
the field's model in the app and the UX demo alike (HS2-FR1Y70). The date helper and syntax help are Kerf `openAnchoredSurface` surfaces
(HS2-8TE69P): the field renders only a hidden `data-ticket-search-surface-state` marker (active
date prefix, help open), and `wireTicketSearchFields` keeps one surface per field and kind in sync
with it through a `MutationObserver` on its root. The surfaces anchor to the field's group (end
edge; start edge at phone widths), open with `initialFocus: false` so typing stays in the editor,
and carry `data-search-field-keep-open` so pressing inside one never collapses the field. The date
helper follows the query (Apply or Enter commits it, and the owner refocuses the editor); help also
closes on Escape or an outside press (the field's own controls and its date helper are
`outsideIgnore`d) through `toggleHelp`. Inside a `wa-dialog` Kerf hosts them in the dialog's
interactive slot (`KF-F52T5D`), so there is no longer an in-flow "external" variant. Kerf does
not clamp a surface's height, so the help body keeps short-viewport `max-height` clamps.
In a form, the sibling `TicketSearchFormField` (same module) renders Kerf's
`SearchField presentation="form-field"`: a visible label, hint, and required marker with the
same inset, typography, and edges as a neighboring Kerf `TextField`, no Toolbar, and the same anchored
helper surfaces, anchored to an app-owned `.ticket-search-form-field` wrapper that carries the
field id for the shared wiring. Its chips keep Kerf's default tint (see above). The saved-view dialog uses it
(HS2-E40KC0); the TicketSearchField demo's "Form field" example exposes it. The remaining field
radius and required-marker details follow Kerf's form tokens (`KF-6P4NAV`). The wrapper is declared to Kerf's composition rule through
`clients/web/kerf.components.json` (`rendersAs`
`@kerfjs/ui:toolbar-control-group`), loaded via `.kerf-ui-profile.json` `catalogs`, so a
Toolbar zone accepts it as the group it renders.

**Managed `SearchFieldModel` evaluation (HS2-HHRYP9, Kerf 5.0.0-beta.59).** Kerf's opt-in
`createSearchFieldModel` expresses the whole ticket search grammar: `tag`, `is`, `has`, and
`attachment` are plain rules with `parse`/`label`; the twelve lifecycle date filters are
hyphenated rule names (`created-after`, `updated-before`, …) whose `parse` is
`parseSearchDate`; quoted values, boolean words, and parentheses behave exactly as the
app's own `consumeSearchTokens` (one separator survives per consumed token), and a `tag`
rule's `suggest` can serve the tag completion, with `choose` committing the chip. That fit
is pinned in `clients/web/src/ticket-search-model-evaluation.test.ts`. Adoption was
deferred because the beta.59 model API had three gaps that a faithful migration needs:
`suggest(input)` could not see the committed tokens, so it could not exclude tags already
filtering the query (`KF-YBJ27D`); `choose` accepted only a current suggestion, so the
date helper could not commit its computed token for the active prefix (`KF-K3EJM5`); and only
`clear()` bumped `editorRevision`, so applying a saved view or restoring a session had no
model action that rebuilds the DOM-owned editor text (`KF-ER975X`). Working around them
would have meant double ownership of the search state (the model's `state` beside the app's
persisted `searchQuery`/`searchTokens` signals) across three surfaces. **Beta.62 closed all
three** (HS2-06Q4MG re-ran the evaluation): a rule's `suggest(input, state)` receives the
committed tokens, `model.commit(value)` commits a computed value for the active `name:`
prefix (invalid values and a missing prefix leave the query unchanged), and
`model.replace(value)` rebuilds the editor text and bumps `editorRevision`. The decision is
to adopt: `HS2-5JXBQY` (now Up Next) moves the three `TicketSearchField` surfaces onto the
managed model, with the syntax help staying app-owned.

With the published Kerf dependency, Select All followed by Backspace or
Delete removes both text and tokens while keeping the empty workspace editor open
and focused for immediate typing. Mixed text/token and token-only queries support
repeated deletion and refill at desktop and mobile widths. The package restores
focus across controlled editor replacement; the application does not reopen it in
a separate callback. A deliberate keyboard focus move out of the empty field still
collapses it, and reopening or pressing Escape retains the normal managed-focus
contract (HS2-GRAQ2K).

Managed Clear restores the replacement editor at the DOM mutation checkpoint, before
the next input task. The first typed shortcut letter therefore belongs to search even
when rendering frames are delayed. Clear observation expires without delayed focus or
caret changes, and a real outside focus handoff remains authoritative. The app only
clears its query/token state; Kerf owns restoration (KF-E1DHC6; HS2-NNNFFR).

For app-owned token edits/removals, `inline-search-caret.ts` restores the caret in
the current task's microtask checkpoint, after synchronous rendering/batching.
It coalesces requests for the same field and respects a newer focus handoff. It
does not defer across animation frames, which could collapse a later replacement
selection and duplicate surrounding text. Both workspace and saved-view fields
cover repeated Backspace/Delete, replacement, clear/refill, and continued typing
(HS2-PR5TNA).

For the collapsible toolbar composition, Kerf's `ToolbarControlGroup` owns the enclosing
border, padding, and focus ring while the child `SearchField` avoids a duplicate
border. Hot Sheet only sizes and places that composition; expansion must not strip the
group's chrome in either the workspace header or workspace-grid ticket rail. The rail
demo binds the same search signals for expansion, query filtering, help, and clearing,
including populated blur and empty-collapse/reopen transitions. Its mode controls project
the shared List/Columns/Notifications state into the selected button and corresponding content,
with search disabled in Notifications (HS2-TNSD4K).

- `SearchQueryInput` — **built**: one multiline editable flow containing ordinary text and
  atomic chips in their expression order, with character-level text wrapping and token-level
  chip wrapping; supports inline tag,
  attachment/media-annotation/commit presence, wildcard-filename, and lifecycle date/time
  tokens. Date chips and help examples use the client machine's locale, relative values
  such as `4h ago` resolve at search time, and ISO 8601 input remains portable and always
  accepted. Complete uncommitted filters already affect results; an explicit space or Enter
  commits a chip, while incomplete bare or quoted values survive incidental focus movement.
  Compact chips preserve the single-line field height; the magnifier, help, and conditional
  clear controls remain vertically centered on the field's first text line when content wraps.
  At narrow browser widths, an expanded production search moves below the project identity so
  the project name remains readable while the query retains the full main-column width.
  Real editable boundaries keep a keyboard caret reachable before, between, and after chips;
  Right Arrow normalizes browser-native element and chip-descendant positions at the final chip
  into its trailing editable text span. Backspace/Delete removes the immediately preceding chip,
  while forward Delete removes the immediately following chip, at both middle and end boundaries.
  Its concise placeholder remains
  ordinary search guidance while a help button
  exposes the complete syntax.
- `TicketSearchField` — **built, demo built**: the shared query editor described above. Its
  catalog demo shows the standalone (dialog-style) field with tag completion, the date
  helper, syntax help, chip commit/edit/remove, and clear; the external-surfaces dialog
  layout; the form field; a collapsible toolbar field in each `layout` (`inline`, `grow`,
  `row`, HS2-8FS5BJ); and the disabled state (HS2-N5G6JS).
- Search suggestions — **built**: typing `tag:` offers readable matching project tags in
  place through Kerf's model-managed suggestion rows (Arrow Down reaches them, Enter picks,
  Escape returns to the editor), while lifecycle prefixes expose a native date and
  optional-time helper — in the workspace header, the workspace-grid rail, and the
  saved-view dialog alike.
- Active filters and removable chips — **built** into the toolbar search; chips
  remain inline without internal truncation, expose labeled edit/remove actions, and return to
  text at the same caret position for editing by button or double-click.
- `SearchScopeToolbar` — **built, demo built** (HS2-4J6764): a Kerf `FloatingToolbar` centered
  at the bottom of the ticket work area, holding a `ToolbarControlGroup` with a two-choice
  `SegmentedControl` (the searched view's name, or **All Tickets**). It appears only while a
  search-bar query is active outside Trash and Ticket errors. The app-owned wrapper sets Kerf's
  public neutral-fill token to the shared floating-control surface, the same way the drawer
  restore control does. While it shows, the workspace's ticket scrollers add its height to their
  end inset so the last row scrolls clear. `wireSearchScopeToolbar` reports the chosen scope; its
  demo exposes both scopes and long view names.
- `MinimizedTicketsControl` — **built, demo built** (HS2-Q8WF64): the current project tab's
  minimized ticket readers as one Kerf `ToolbarControlGroup` (Lucide `layers-2`) for a
  `FloatingToolbar`. AppShell's `minimizedTickets` slot places it in the terminal drawer's
  restore corner while the drawer is collapsed and in its own bottom-end `FloatingToolbar`
  otherwise. One ticket restores on click; several use a `PopupMenu` trigger with a corner
  `Badge` count, one item per ticket (its number, the title as the item's `description`, HS2-E7AR4S)
  with a draft `Badge`, then Restore All and Close All. The app
  handles its delegated actions; its demo shows none, one, three, and four tickets with and
  without drafts.

Saved views are created and managed from the Views section rather than from a separate
search overlay. The controlled open state and native dialog autofocus own initial name
focus; delayed application work must not redirect immediate query typing or reopen a
cancelled dialog. Programmatic Create/Edit transitions also synchronize the name's live
Web Awesome value before native autofocus, so dirty values cannot survive reopen while
ordinary input continues updating controlled state (HS2-ZQNW62). Query token editing
retains its independent caret restoration.

`SavedViewDialog` edits custom views through the existing query field. The workspace
and terminal rail use the same query grammar ([06](06-clients.md) §6.3).

### 3.5 Selection and batch actions — partial

- `SelectionBar` and persistent `BatchActionMenu` integration — **planned** (HS2-4CAN74).
  The selected-row context menu supplies the current batch actions.
- `TicketContextMenu` — **built**: shared list/board menu with Lucide icons, checked
  metadata submenus, stable field/value action contracts, capability-aware category/status/
  priority changes, add/remove tag dialogs, and confirmed soft deletion. Bulk writes use
  fresh provider concurrency tokens and participate in field-aware Undo. Capture-phase
  composed-path containment keeps shadow-DOM menu interactions open and dismisses on every
  true outside pointer-down or Escape.
- `BulkTicketDialog` — **production + demo built**. The app uses it for the add-tag and
  remove-tag dialogs (remove mode offers the selection's tags as Web Awesome buttons
  that fill the field), the bulk delete
  confirmation, and the Empty Trash confirmation with its busy and error states. The
  `bulk-ticket-dialog` UX demo's Presentation setting previews each of these, and Reset returns to
  add-tag. Fixture stand-ins handle Cancel, choice, submit, confirm, and dismissal (HS2-PS9BQV).
- `TicketGroup` — **production + demo built**. The list and board columns share this
  collapsible group (HS2-WZ3JGZ, HS2-HV8S4Y). A Kerf `SunkenPanel` holds a `ListHeader` disclosure (size
  `m`, wrapping, with a count) and the group's tickets; the panel's `outlined` state marks a
  drag target. The header uses `leadingEdge="summary-row"` so the title starts on the ticket type
  icons' left edge at every width, and its `overflowAction` button ("_name_ Group Actions") opens the
  production `TicketGroupContextMenu` without toggling the group (HS2-HKXSB1). The `ticket-group`
  demo has name, collapsed, duplicate-name, and drop-target settings with Reset; the overflow
  button or a right-click on its header opens the menu (Select All in Group, Rename Group…,
  Ungroup, and Merge Duplicate Groups for a duplicate name). Behavior: [35-ticket-groups.md](35-ticket-groups.md).
- `TicketGroupDialog` — **production + demo built**. New Group and Rename Group use
  Kerf `DialogSurface` with a required Group Name `TextField`, live inline
  duplicate-name validation, and busy and failed-write states. The `ticket-group-dialog` demo's
  Presentation setting previews each state, and Reset returns to New Group (HS2-TX17CM, HS2-8CDFKR).
- `CopyMoveTicketDialog` — **planned** (HS2-77M88K).
- `UndoToast` and `UndoHistory` — **planned** (HS2-4CAN74).

## 4. Ticket inspector, reading, and editing

### 4.1 `TicketInspector` — feature floor

The trailing inspector shown in the wireframe. `TicketInspector` is **demo built**
as a focused shell around separately demoed `TicketInfoPanel`, `TicketTimeline`,
`TicketCodeReview`, and `TicketAttachments` components, plus the Up Next toggle, close/reopen, and controlled
tab routing. Its AppShell composition projects the same shared active-tab state rather
than substituting a hardcoded default. When one row has been selected but its full ticket
is still loading, AppShell keeps the visible inspector region mounted and shows the
placeholder in place; it never removes and re-adds the sidebar during that transition.
The zero-selection placeholder omits the otherwise-shared Toolbar divider so the empty
navbar does not leave a stray rule above its centered guidance. Loading and
multi-selection placeholders keep the divider to preserve their intentional state boundary.
While a live claim is held, the header leads its status notices with a `LiveClaimNotice`
(holder, the shared activity slot with either a 16.8px ETA ring or an indeterminate spinner,
and the row's time-left label or `Soon`); the demo's
**Live claim** setting exposes none, with an estimate, past its estimate, and without an ETA
(HS2-QKNQXC).
The copyable ticket number sits in the header toolbar's **leading** slot for both the sidebar
inspector (HS2-9MCJ2B) and the reader dialog (HS2-FZ5HB2); it centers only for the terminal
ticket rail, whose absolutely positioned back button occupies the leading edge. `slugPlacement`
overrides this per composition (the rail passes `center`). GitHub Issues display
`#number` in this toolbar while the button's copy target remains the canonical
`owner/repo#number` identity. Clicking it uses the shared `copyText` helper
(`clients/web/src/copy-text.ts`, also used by the repository-file and attachment Copy
actions). When Safari refuses the Clipboard API inside the click, the helper copies
through a temporary selection in the same gesture and restores focus and
selection, so a copy never fails intermittently (HS2-1A2BQR). The section strip uses Kerf
`TabBar`/`TabBarItem` with automatic keyboard activation and one selected, roving-focus tab.
The inspector owns one 8px outer inset and removes the TabBar toolbar padding; its auto
width includes those margins within the available space. The rail keeps a 4px inset,
and each equal-width segment has a full-width selection target with its icon, responsive
label, and optional attachment count centered together. Sidebar labels remain visually
hidden but accessible, while wide readers display them (HS2-GZN2HZ, HS2-WKGMN4).

Structured close outcomes are available from the single-ticket context menu when the
owning provider advertises both close and close-reason support. `TicketCloseDialog`
offers Completed, Not planned, Duplicate, and Obsolete; Duplicate requires searching for
and selecting a distinct canonical ticket before submission. Search results reuse
`ListItem`, the reason control reuses `Select`, and validation prevents self-reference.
An exact ticket number match appears before other search results, even when its provider
returns it later; matches from multiple projects keep their relative provider order.
The form separates peer regions by 16px and uses 8px within result/selection groups,
with a 4px inset around the result list.
Closed tickets retain a visible outcome in the inspector, and duplicate outcomes link to
the canonical ticket instead of relying on a freeform explanatory note. Canonical tickets
render reverse duplicate backlinks as shared menu rows labeled with both project and slug;
same-slug sources remain unambiguous, and a compact status message names registered
projects with recognizable sources that could not be searched without hiding results from
accessible projects. Deleted checkouts and recreated directories whose former git source no
longer contains HS2 store metadata are stale registrations, not user-facing partial failures.

- `InspectorHeader`
  - ticket identifier
  - full multi-line title at wide widths; the sidebar and reader cap static titles at
    three lines on phone widths, with a Show full title / Collapse title control whose
    state is independent per ticket and presentation (HS2-11F5F7)
  - capability-aware inline title editing with debounced persistence; the editor is a
    one-row textarea that wraps a long title onto the same lines as the static heading and
    grows with its content in the sidebar and the reader, at wide and narrow widths, without
    depending on `field-sizing`. A title stays one line: Enter finishes the edit through the
    blur autosave instead of inserting a newline, and pasted line breaks collapse to spaces
    (HS2-98ZVPE). Only the surface that started the edit shows the editor: a reader edit leaves
    the sidebar behind it on its static heading, and the reverse. The editor's focus ring is a
    `:focus-visible` treatment, so an editor that has lost focus no longer looks focused
    (HS2-2M5BBN)
  - up-next/star toggle
  - close/collapse action
- `InspectorTabBar`
- `TicketInfoPanel` — **demo built**: metadata; safe Markdown details on a white
  basic-note-like surface; blocked reason before Details with its header outside the
  gray reason box; tags; notes with collection-derived counts; and provider/update
  provenance. Kerf `ContentItem` owns the framed Details surface (including its warning
  appearance), the blocked-reason editor frame, and their inset; `SunkenPanel` owns the
  lowered read-only blocked reason. Status and Details keep their public `ListHeader`
  sizing tokens and a small parent-owned gap to align with Category. Preview,
  editing, read-only, reader, and loading states share that spacing (HS2-S6S709).
  Status places its existing status
  picker and optional Blocked badge in `ListInsetControl`. The metadata section owns
  the outer inset, so the control row adds no border or padding around the badges;
  their edges align with the Category field, while their own styling and read-only
  behavior remain intact (HS2-AHADNK).
  Its intrinsic-width boundaries keep both metadata columns, long
  unbroken details, and long note bodies inside the inspector at narrow widths;
  wide Markdown tables and code blocks scroll within their own content surface.
  The sidebar follows the kerf 8px-grid inset (HS2-EQEGGG, refined in HS2-R64ETQ):
  the shared `TicketInspectorPanel` wrapper (`ticket-inspector-panel.tsx`) keeps each panel's
  `data-component`, ARIA, and drop-target identity, while an inner Kerf `List` owns the section
  stack and its 24px spacing (HS2-EXTPGJ). The wrapper gives each child (section, notes,
  provenance) an 8px edge inset; these children own no extra border/padding of their own. Bordered
  surfaces/cards/fields therefore sit their own 1px border on the 8px column and own their 8px
  padding, so their text lands at 17px; headers and other non-bordered content get a 1px
  transparent inline border + 8px padding to align their text to the same 17px column. There
  are **no negative margins** — nothing breaks out of a padded parent. The compact tabs use the
  same 8px margin. Since `@kerfjs/ui` 5.0.0-beta.17, Category and Priority use the selects'
  native labels in a two-column grid: the shared Web Awesome theme gives each field the canonical
  1px + 8px content inset and aligns its ListHeader-style label with its value, eliminating separate
  inset wrappers and label-suppressed controls. The Code Review and Attachments panels
  follow the same rule (heading at 17px, evidence/commit/attachment surfaces at the 8px column).
  The wider reader modal keeps its own generous inline padding through the column's
  `presentation="reader"` variant, so its sections do not add the 8px margin on top.
  Pending Jira operations sit in a warning `ContentItem` with an inner Kerf `List`; their
  retry and discard controls remain app actions.
  The reader uses Kerf `DialogSurface` controlled stacked layers (KF-XGX98A, HS2-F25C3V).
  Each layer has a stable identity and native modal presence; the front layer owns focus and
  modality, while covered layers stay inert. Kerf owns the 1024px preferred width, 24px desktop
  and 16px phone gutters, viewport height, offsets, and in-dialog overlay host. The app saves
  edits on `kui-request-close` before clearing the layer's open state.
  **Style ownership (HS2-MGVE50):** each panel styles only its own markup in its own stylesheet —
  `TicketInfoPanel` (`ticket-info-panel__*`), `TicketTimeline` (`ticket-timeline__*`),
  `TicketAttachments` (`ticket-attachments__*`), `TicketCodeReview` (`ticket-code-review--panel`),
  and the loading skeleton. Timeline elapsed labels use Kerf `Text`; its stylesheet draws the
  chronological rail and positions those labels. Code Review uses Kerf `List`, `Row`, and `Text`
  for the section stack, comparison prompt, commit metadata, and generic copy; its stylesheet
  keeps evidence, comparison, and commit-graph geometry (HS2-K3Y609). The skeleton renders no
  other component's classes (HS2-XBHADT): it lives
  in `ticket-inspector.tsx` beside the chrome it reuses, and its body composes the
  `TicketInfoPanel placeholder` variant, which in turn composes `TicketNotes placeholder`. Both
  variants keep the real chrome and draw the unknown values as Kerf `Skeleton` blocks, inert and
  hidden from assistive technology. The skeleton's tab strip uses the loaded sidebar inspector's
  icon-only `TabBarItem`/`TabBar` props, so all four tabs fit at phone width (HS2-MYS1MR). The column no longer restyles descendant `h2`/`p`, so Markdown
  headings, paragraphs, quotations, and activity-note text inside the inspector use their own
  component typography; the Details editor aligns to its surface through `MarkdownEditor`
  `inset="flush"` instead of a padding override, and the reader's card-free chrome and title size are
  `TicketInspector` reader-presentation variants. The title is the inspector's own
  `.ticket-inspector__title` element (with a `--reader` modifier) rather than a header `h1`
  descendant selector. Persisted editor heights (`ticket-editor-size.ts`) differ per presentation,
  so the inspector passes the Details size to Kerf EditorFrame through its typed property
  (HS2-6NBH0W). A stored fine-pointer height takes precedence, and unsized Details grows with its
  text. Coarse-pointer browsers with native content sizing ignore the stored height
  (HS2-DYAR0S, HS2-VMZST8). The blocked reason and note editor keep their own height tokens. The inspector
  reuses the same `ListHeader`/`ListItem` primitives as the left project sidebar for Details, Tags, Notes, Block ticket,
  and Add note. Headers and content align by their text/icon inset while bordered
  surfaces remain flush below their headers without a second indentation level.
  App-owned spacing follows Kerf's semantic rhythm: 4px inside tight label/action
  clusters, 8px within one surface, 16px between homogeneous attachment groups,
  and 24px between the inspector's differing major sections (HS2-4Y6SM9).
  Editable tags use the shared `ListHeader` with a trailing icon-only Add tag action,
  matching the Views header, and a uniquely targeted anchored popover in sidebar and
  reader instances. The popover contains a Kerf Combobox that snapshots unused tag suggestions
  on open and offers creation for typed tags. Shared wiring also serves ProviderSetupForm so
  keys are handled once (HS2-C32ERK). The field
  supports repeated Enter/comma additions, dismisses with Escape while restoring trigger
  focus, remains within the narrow viewport, and follows the canonical 16/8/4 spacing hierarchy.
  An unblocked ticket exposes a full-width shared-menu `Block ticket` action without an
  otherwise-empty `Blocked reason` heading. Its controlled editor flushes on blur,
  preserves the saved reason, and creates the adjacent status `Blocked` pill.
  - `TicketTimeline` — **demo built**: chronological activity shown as time-ago and a
    concise headline along a continuous dot/line track; durable ticket activity omits
    the full note body/subtitle, and its displayed event total is derived from the
    rendered entry collection; the "With AI Usage" example keeps elapsed time in the
    time column and aligns per-gap token/model text with step names (HS2-XQTCBA), with
    the ticket's usage total below the rail
  - `TicketCodeReview` — **demo built**: ticket-associated commit subjects, abbreviated
    SHAs, dates, two-line Markdown body previews with click-to-expand full messages,
    configured-tool status, individual commit actions, adjacent-range actions, and the
    repository A/B comparison banner/labels. The catalog exposes configured,
    unconfigured, empty, loading, and error states; actions are disabled without a
    configured Git diff tool. Its shared sidebar/reader/repository presentation uses 16px
    between major review regions, 8px within cards and rows, and 4px for connected
    metadata/icon clusters while retaining explicit graph/control geometry (HS2-4Y6SM9).
    The A/B side toggle is a Kerf `ToolbarControlGroup` with `selectedChrome="filled"`
    and real `aria-pressed` values, and commit bodies use the inherited-tone, small,
    compact `MarkdownPreview` variants; the review stylesheet styles no other component
    (HS2-7RY5GK). Its `embedded` presentation (the repository status popover) marks the root
    `data-embedded` and owns the 16px gap below its heading, so hosts never style its header
    (HS2-4APEJP).
  - `TicketAttachments` — **demo built**: attachment rows with a subtle count badge beside
    the aligned section heading, plus Kerf `FilePickerTrigger` (Add) and `FileDropZone`
    entry points routed through the shared `routeFilePicker` (HS2-VHY325). The zone's Kerf
    `dropScope` covers the full attachments surface: file drags highlight it and a drop anywhere
    there attaches once; attachment regroup drags leave it unhighlighted (HS2-P413MB). The app
    handles reader inspector and shell rail drops outside that surface. No
    redundant total line is rendered below the collection.
    Each row is a neutral Kerf `ContentItem` holding a Kerf `Row`, a truncating `Text` name,
    and a plain Kerf `IconButton` More Actions trigger, inside an unstyled app-owned wrapper that
    carries the drag source and row identity Kerf roots protect (HS2-K9HSXZ). Each batch is
    titled by a 16px semibold wrapping Kerf `Text` heading with a plain `IconButton` Edit action
    (double-clicking the heading is a shortcut); the label editor is a compact Kerf `TextField`, and the
    purpose is a caret-free inline Kerf `Select` whose selected value renders as an info `Badge`
    (Uncategorized carries the `uncategorized` sentinel value). The transient New group target is
    an info `ContentItem`. The stylesheet keeps only app-owned rules: the row wrapper cursor,
    batch and New group drag-over outlines, and the media grid.
    The More Actions row button has a file-specific hover tooltip. Open, download,
    copy-reference, and remove icon buttons have explicit accessible
    names and visible hover/focus states. Double-clicking the row uses
    the same Open action; action-button double-clicks do not bubble into the row action.
    The inspector and TicketRow are also attachment drop targets. `editable={false}` is the
    append-only variant for providers without `attachment_edit` (HS2-HSA64D): browse/drop stay,
    names become links, and the menus, dragging, and batch label/purpose editing are omitted;
    `removable` (default `editable`) with `editable={false}` is the delete-only variant for a
    provider reporting `attachment_delete` (Jira, HS2-51ADSG): the same read-only links, plus a
    row menu of kind `remote` (`AttachmentContextMenu` offers only Download, Copy reference,
    and Remove); `enabled={false}` shows the unsupported notice. The demo shows all four
    variants.
    `editingLabelBatch` names the batch (`AttachmentBatch.key`) whose label editor is open; the
    caller owns that state through `attachment-label-editing.ts`, so a rerender never closes the
    editor (HS2-SG0AZY). `TicketInspector` forwards it as `attachmentLabelEditing`.
    `editingLabelDraft` (forwarded as `attachmentLabelDraft`) is that editor's controlled draft.
    `createAttachmentLabelEditor` owns the label's autosave contract for the app and the demo:
    a 150 ms recovery copy, one merged write on blur, Enter, or page hide, and restore on
    reopen (HS2-0QQHSZ).
- `TicketMetadataEditor`
  - `Select` — **demo built**: compact, icon-bearing Web Awesome select foundation
    shared by ticket category and priority controls, including selected-value and
    popup-option icon/color projection with the same measured `0.5rem` icon/label
    gap used by custom-command `ListItem`s;
    the light-DOM icon margin explicitly overrides Web Awesome's slotted default.
    Consumers may supply a custom selected-value renderer while retaining the shared
    option list, keyboard behavior, spacing, and typography
  - `TicketCategorySelect` — **demo built**: configured category icons and colors in
    both selected-value and popup-option presentations
  - `TicketPrioritySelect` — **demo built**: semantic priority icons in both
    selected-value and popup-option presentations
  - `TicketStatusMenu` — **demo built**: Kerf `PopupMenu` owns the button, focus ring, and pointer cursor around an app-owned `StatusBadge` trigger presentation. The Started item contains six phase
    actions plus No phase for git-backed tickets; other providers omit that submenu.
    The menu keeps the canonical order: Not started, Started, Completed, Verified,
    then a separator before Backlog and Archive. Each status action has its semantic
    Lucide icon. The phone anchor leaves space above the status list for the Started
    submenu.
  - `StatusPicker`
  - `StatusBadge` — **built**: readable status text on a Kerf `Badge` whose semantic tone
    follows the status (HS2-3FMK0T), optional reinforcing Lucide icon, filled/plain appearances,
    and regular/compact sizing; every public variant is exposed with unit and bidirectional `/ux-demo` coverage.
    `BlockedBadge` renders Kerf's solid `Badge` directly, identified by `data-blocked-badge`
    (HS2-PQHN1J). Menu interaction is composed by `TicketStatusMenu` through Kerf's
    `triggerContent` API (`KF-PHGQ6D`).
  - `ConfidenceCalibration` — **built** (`components/confidence-calibration.tsx`,
    HS2-Q1WCCY): a project's per-band calibration table, with a reopen-rate bar and
    recent completions. Its `/ux-demo` entry exposes the report, empty, loading, and error
    states.
  - `PhaseReport` — **built** (`components/phase-report.tsx`, HS2-QYXMM7): a project's
    per-phase durations (tickets, wall and active median/p75/p90) with From/To date fields.
    Its `/ux-demo` entry exposes the report, empty, loading, and error states.
  - `RepositorySize` — **built** (`components/repository-size.tsx`, HS2-QF44T7): git object
    and attachment sizes for a project's code repository and each ticket store against
    GitHub's limits. It composes `ListHeader`, `ValueTable`, `Badge`, and a warning or
    danger `StateBanner`. Its `/ux-demo` entry exposes these states: within limits, over
    the soft limit, over the hard limit, unsupported and unmeasured sources (including a
    store that shares the code repository), loading, and error. Dedicated Git stores
    also expose full attachment-compaction review, exact confirmation, pending/error
    feedback, force-push result, and collaborator recovery guidance (HS2-RFJ1GN).
  - `ConfidenceBadge` — **built** (`components/confidence-badge.tsx`, HS2-A0Q6G6): the
    banded AI completion confidence. The `compact` pill is used on note cards and ticket
    list/board summaries; `labeled` is used in the inspector/reader header. Its own
    `/ux-demo` entry exposes both appearances across all four rubric bands. Kerf's `Badge`
    is the root (HS2-PQHN1J): its `icon`, `title`, labeled-image `label`, and `rootAttributes`
    (`data-confidence-badge`, `data-band`, `data-confidence`) replace the former wrapper span
  - assignee/reviewer/claim fields when supported
  - capability-aware validation and unsupported-field explanation
- `TicketDetailsSection` — section header remains outside its visually distinct
  bordered Markdown surface, matching Notes hierarchy; single-click the rendered details
  (or the empty prompt) or use its keyboard action to begin editing, while links and
  other controls inside the Markdown keep their own action (HS2-H1K9YY). In write
  mode the textarea owns the complete bordered surface, with content inset by internal
  padding and the native vertical resize handle at the surface's outer corner.
- `TicketTagsSection` — **built**: controlled chips with capability-aware removal,
  duplicate-safe creation, and native autocomplete suggestions shared by inspector
  and reader
- `TicketAttachmentsSection` — **built**: aligned inspector gutters, a subtle heading count,
  a single accessible Lucide ellipsis per file,
  with click/right-click parity through the shared ListItem-based Open, Download, Copy
  reference, and Remove context menu, plus a
  responsive, full-width square contained image-preview grid feeding the shared full-screen
  arrow/keyboard/swipe gallery
- `AttachmentGallery` — **built**: square-cornered contained/covered image and video media,
  with a layout-owning playback footer, an initial video poster, custom play/scrub/time controls,
  and a click-persistent volume popup containing its slider and mute action; the popup is a Kerf
  `openAnchoredSurface({ tone: 'dark' })` surface (KF-MN71AB, HS2-HTRFDS) that owns its chrome and
  Escape/outside dismissal, and annotation intent toggles are Kerf multi-select `ChoiceChips`
  (KF-6VV36X). Clickable wireframe-style
  annotation ticks and draggable plus keyboard-adjustable bracket endpoints cover selected timed
  annotations. High-frequency playback and scrub updates stay inside the gallery DOM, and gallery
  teardown releases the video decoder/resource. Native video controls stay disabled so the component
  has one consistent cross-browser control surface. The `/ux-demo` state exercises popup open,
  mute, volume, click-away dismissal, timed annotations, and close/reopen transitions. Its video
  plays a served local clip (`clients/web/public/ux-gallery-video.mp4`, and `.mov` for the
  attachment list), synthetic 6-second H.264 test patterns from
  `clients/web/scripts/generate-ux-gallery-videos.mjs`; Play, Pause, and seeking drive the real
  element (HS2-DRDH36). Its Kerf
  `Toolbar`/`ToolbarControlGroup` chrome follows a 24px media inset, 16px peer-group/popup rhythm,
  and 8px within-control rhythm while retaining explicit media-control geometry (HS2-4Y6SM9).
- `TicketNotesSection`

### 4.2 Details and reader surfaces — feature floor

- `MarkdownPreview` — **built**: HS1-parity `marked` rendering with GFM tables and
  task lists, line breaks, links, images, fenced/inline code, blockquotes, lists, and
  headings. Raw HTML is escaped and unsafe link/image protocols are rejected. Long
  tokens wrap, while intrinsically wide tables and code blocks remain locally
  scrollable rather than widening an inspector or reader. Block rhythm uses Kerf's
  16px group spacing, headings step from 16px to 24px by level, and tight inline/list
  relationships use 4px or 8px.
  Ticket-aware note previews additionally resolve local and cross-ticket attachment
  references, inline supported images, and expose host-native actions.
  Consumers choose presentation through props rather than restyling `.markdown-preview`
  (HS2-7RY5GK): `tone` (`default`; `inherit` takes the container color but keeps link
  color; `inverse` carries the container color into links and gives inline code a deepened,
  outlined chip that keeps AA contrast on loud fills such as the AI user bubble, HS2-WS438X), `size`
  (`default`; `small` is the 12px/1.4 secondary scale; `inherit` takes the container
  font), `density` (`default` 16px block rhythm; `compact` 4px; `flush` 0), and `media`
  (`full`; `thumbnail` crops attachment images into a 192 x 112px box). `format`
  (`markdown`; `plain` escapes the source as one paragraph that keeps its line breaks and
  links only ticket references, used by the blocked reason, HS2-HYGBAQ). The
  `MarkdownPreview` UX demo shows every variant on the surface it is designed for.
- `MarkdownEditor` — **demo built**: rendered preview by default, single-click/keyboard
  to edit (non-empty or empty content alike; a click or Enter on a link or other control
  inside the rendered Markdown keeps that control's action, and a double-click's repeat
  press keeps the new editor focused, HS2-H1K9YY), persistent controlled
  draft, a Kerf EditorFrame for standalone, embedded, and expanded editing (HS2-6NBH0W),
  vertically resizable embedded details with padded text and an
  outer-corner resize handle, inline/expanded presentation, and 150 ms debounced autosave without routine
  Save/Cancel actions. Internal editor controls preserve editing; external blur flushes.
  The embedded appearance reuses the same behavior in inspector and reader without a
  redundant standalone toolbar or save-status footer; `inset="flush"` (demoed beside
  `appearance` in the UX demo settings, which open from the demo's Settings button and
  reset to standalone/padded, HS2-QBR5HC) drops the preview/source padding when the host surface
  owns the inset, as the inspector Details surface does (HS2-MGVE50); the real inspector persists edits
  through its checkout. Live ticket refresh is field-aware: unrelated changes merge into
  the inspector while the draft remains mounted, remote-only changes to an untouched
  draft are adopted, and only a divergent edit to the same field opens the shared
  side-by-side `TicketFieldConflict` editor for choosing the remote text or applying an
  edited merge. Each conflict version is a Kerf `ValuePreview` (KF-CMCV6N) inside a
  `SunkenPanel`: Kerf owns the bounded, keyboard-scrollable window, literal newlines, and
  long-token wrapping, and the caption names the preview (HS2-D96E4W).
  The standalone editor's fixed toolbar/scrolling textarea frame remains app-owned pending
  KF-Y94JQG; its embedded and flush modes retain the host's surface geometry.
- `NotWorkingDialog` — **demo built**: an explicit completed-ticket failure report
  accepting a note and/or pending evidence. It retains input after failures, prevents
  accidental light dismissal, and invokes one capability-gated atomic provider operation
  that publishes the complete report and reopens as Not Started + Up Next.
- `PendingAttachmentPicker` — **demo built**: reusable browse/drop evidence staging
  with long-name ellipsis and per-file removal before submission.
- `InlineEditableField`
- `ReaderButton`
- `TicketReader` — **built in the demo and real web shell**: on desktop, a nearly
  full-browser-height dialog with exactly 24px of backdrop above and below, presenting
  the actual `TicketInspector`, preserving its metadata editing, tabs, attachments, timeline,
  Markdown details, notes, and controlled state rather than maintaining a reduced
  parallel reader implementation. The inspector exposes a Reader action, reader content
  uses its full available width, and details/notes retain their normal direct editing
  affordances without a separate reader-wide Edit mode. The reader demo projects its own title,
  draft, and title-editing signals, so double-clicking (or Enter on) the reader title shows the
  reader-presentation title input in the catalog and autosaves on blur (HS2-0VFPD5). In-progress inline details
  drafts carry into the larger surface without losing focus or content.
  Kerf's `DialogSurface` supplies native modality and focus confinement and delegates
  nested-control Escape handling to the platform. Closing flushes pending edits before the
  reader stack updates and restores focus. Ticket-reference links push exact
  project-qualified, read-only `TicketReader` layers without changing the
  main project/ticket selection. Navigation may recurse; only the top layer is modal and
  interactive, and Close/Escape unwinds one frame before restoring focus to its originating
  link (or the work area if that opener disappeared). A compact project/depth header distinguishes stacked same-slug readers and remains
  usable at narrow viewport widths. Large reader text sets one unitless reading scale
  (`--hotsheet-reading-scale: var(--hs-reader-text-scale)`, 1.5) on the reader's own root; Markdown
  previews and sources, note bodies, feedback prompts, choices, and response editors multiply their
  own ordinary sizes by it, so every element is exactly 1.5× without the reader restyling them
  (HS2-MGVE50). On phones the workbench pushes the same inspector content onto its navigation stack.
  The stack owns Back, and its pinned header and scrolling content share the reader frame so the
  ticket, draft, and active editor carry across presentation changes (HS2-AZTESX).
- `TicketReaderLoading` — **built in the demo and real web shell** (HS2-5P2WK0): the reader modal
  while its ticket loads. It shares `TicketReader`'s `TICKET_READER_DIALOG` geometry and is the
  frontmost reader layer. It holds `TicketInspectorSkeleton`'s `reader` presentation: the known
  slug, a live Close that cancels the open, segmented tab placeholders, and Skeleton values, marked
  `aria-busy`. `ticket-reader-pending.ts` shows it only for a load still pending after 100 ms, and
  the reader replaces it.
- `UnsavedChangesGuard`

### 4.3 Tags — feature floor

- `TagList`
- `TagChip` — **built**: Kerf's removable `Chip` primitive rendered directly, carrying the
  stable domain identity as Chip's `data-item-id` with no wrapper or stylesheet (HS2-ET9109), compact quiet rounded default presentation plus
  optional variants (mapped onto Chip tone, appearance, shape, and size; Hot Sheet `brand`
  uses Kerf's `info` tone since beta.76), disabled/removable
  behavior, unit tests, and interactive `/ux-demo` coverage. Removal is Chip's delegated
  `remove-tag-chip` action; the owning feature resolves the tag from the chip's `data-item-id` and mutates
  the ticket (HS2-HJEHRW). Hot Sheet owns no chip chrome.
- `ChoiceCard` — **built** (HS2-V7PCS6): a `label` framing a native radio or checkbox with a title,
  an optional quiet description, and checked (`tone="brand"` default or `"danger"`) and disabled
  states. The input stays native, so the owning feature's delegated handlers and tests read it by
  `name`. Cards fill their column, overriding Web Awesome's native `fit-content` radio and
  checkbox label rule. The ConversationExportDialog scope, bundle, and write-mode choices compose it.
  `/ux-demo?component=choice-card` exposes the type, tone, description, and disabled variants.

The component catalog records composition relationships. A left-aligned “Related
components” menu in the main demo footer uses the shared `Select`. It lists `Used by`
first, then a separated `Uses` section when both exist; headings carry the relationship
meaning and each option uses the same evocative component icon as the catalog sidebar.

Production web component CSS is colocated in `clients/web/src/components/` and imported
by its component module. The `/ux-demo` stylesheet owns only catalog shell, inspector,
and stage presentation, ensuring the demo exercises the same CSS the real app imports.
Application-level render boundaries follow the same ownership rule: `MainShell` and the
inspector surface live under `components/`, while `main.tsx` only derives their state and
props. Project-opening, notification-inspector, terminal-rename, initial empty/restore,
and inspector surfaces are component modules rather than inline `main.tsx` definitions;
the standalone visual states are represented in `/ux-demo`.
Application interaction registration is organized as a matching feature hierarchy in
`main.tsx`: project lifecycle, repository, navigation/tabs, terminals, ticket selection,
views, commands/AI, notifications/links, search/composer, attachments, inspector/editor,
and shell/global behavior each have a named wiring boundary. The boundaries run in their
original order and retain the single `document.body` delegation root, so organization does
not alter event ordering, propagation, or dynamically rendered target support.
Both the real app and `/ux-demo` load `@kerfjs/ui/webawesome.css`, then
`clients/web/src/hot-sheet-tokens.css`. Kerf owns the generic surface, text, brand,
success/warning/danger, spacing, radius, focus, shadow, light/dark, and Web Awesome
theme contracts. The local file defines `--hs-*` only for Hot Sheet domain concepts
that Kerf cannot name: ticket-state rails, priority colors, terminal background,
reader scaling, and the shell-divider alias.
At this shared document boundary, an explicit root `data-theme` selects a single
`color-scheme`, overriding the library foundation's system preference without replacing
its palette. Catalog light/dark selection therefore controls components independently of
the operating-system preference and survives reloads (HS2-0DD4XQ).
The production shell and UX-demo chrome both consume this
same contract. Raw product palette values are defined only in
`hot-sheet-tokens.css`; component, demo, and development-tool styles select semantic
surface, text, border, status, focus, overlay, and shadow tokens. Translucent effects
derive from those tokens with `color-mix()` instead of embedding a second palette.
User/provider category colors remain local application data because they are persisted
choices, not component styling. Component font sizes likewise use Web Awesome's named
`--wa-font-size-*` scale; components do not invent intermediate sizes. For example,
the view-mode notification badge uses `--wa-font-size-3xs` rather than a one-off
`.57rem`. Unit policy scans every client-owned stylesheet and rejects raw color values
outside the product-token boundary or numeric component font sizes, so new variants cannot silently
reintroduce either kind of drift. One-off layout geometry may remain local when it
describes an actual component measurement rather than a reusable visual meaning.
Actionable context-menu entries consistently pair their text with meaningful Lucide
icons; structural separators do not require icons.

- `TicketTagEditor` — **built**: shared tag list, compact add control, autocomplete,
  normalization, duplicate prevention, removal, and unsupported-provider state

### 4.4 Attachments — feature floor

- `TicketAttachments` — the existing attachment-list surface, with browse/drop input,
  durable row identity, accessible icon actions, and row double-click-to-open behavior;
  it remains shared rather than being duplicated by a separate `AttachmentList` component
- `AttachmentRow`
- `AttachmentPicker`
- `AttachmentDropZone`
- `AttachmentProgress`
- `AttachmentActions` — open, copy reference/path, reveal, download, remove
- `AttachmentPreview` where the media type and provider permit it

### 4.5 Notes and activity — feature floor

- The empty Notes message uses `ListInsetText` with horizontal-only geometry: its
  text aligns with the Notes heading and bordered content, while the owning section
  supplies the outer inset. It remains visible for read-only tickets and yields to the
  note composer or actual notes without adding vertical padding (HS2-D4VEE8).
- A ticket inspector, terminal rail or reader reuses its unchanged note rows while the rest of
  the app renders. Refreshing a note or opening its editor preserves the row identity, other
  notes, and the caret in an editor that stays open. A note conflict appears directly beneath
  its note, and stacked readers keep independent rows and drafts (HS2-0BGD46).
- `NoteList`
- `NoteCard` — **demo built** with distinct regular, status, feedback-needed,
  feedback-draft, and activity presentations sharing stable author, timestamp, vertically resizable edit body,
  an optional banded AI completion `ConfidenceBadge` (all four rubric bands shown in the
  demo; HS2-DWTJ43),
  Kerf `Row` for header/action and editor action layout, `Text` for kind, time, and author
  copy, `List` for feedback stacks, `Badge` for the inline add affordance, and Kerf `Button`
  for note and inline-reply actions (HS2-CDPB73),
  contained long-token wrapping, and note identity;
  `density="compact"` selects the tighter 11.2px/8px inset and 9.6px radius used for every
  kind in the TicketNotes list, while the default `comfortable` density keeps the canonical
  card inset; the demo shows both (HS2-7RY5GK);
  stored cards include a visible Kerf PopupMenu action button and share its repair
  action with right-click and keyboard context opening (HS2-5E8Y9R);
  the same menu offers explicit type, activity/status summary, and confidence
  correction dialogs with provider capability reasons (HS2-Q0GWXT);
  a single click (or Enter/Space) on an editable note enters its controlled, blur-flushed
  autosaving editor, while links and controls inside the note keep their own action
  (HS2-H1K9YY).
  The module also exports its body editor (`NoteEditor`, with feedback-response and action
  variants) and the full-width `RespondToFeedbackButton` beside `FeedbackPrompt`, so
  `TicketInfoPanel`'s marked-description feedback composes them instead of rendering
  NoteCard's private classes (HS2-3X404M).
- `NoteRepairReview` — **demo built**: the AI conversation's question about a proposed note
  repair, rendered after the last message through `AIConversation`'s `prompt` slot in the
  shared `NotificationCard` frame. It shows before/after text, note metadata, and
  unavailable-operation reasons, then offers Close Without Applying, Discuss, and Apply
  Changes; Apply is absent when the proposal cannot be applied (HS2-5E8Y9R, HS2-YP9WXV).
  Before and After are named Kerf `SunkenPanel` regions with a bounded scrolling `List` and
  monospace `Text`; the After text's added or replaced spans are Kerf `Mark` inside a native
  `u`, so changes carry an underline as well as the warning-quiet fill (HS2-P4ZW5Q; marked
  ranges in `ValuePreview` requested upstream as KF-Z6DKKA). The demo covers proposed,
  rewritten-text, highlighted Markdown rewrite, long-note rewrite, cannot-apply, no-proposal,
  and ticket-changed states, and the `AIConversation` demo's Note Repair Question state shows it in place.
  HS2-TTYCWS Design v2 is available in the AIConversation catalog as two mock-only
  states (Note Repair Problem Prompt and Note Repair Highlighted Preview). The
  problem prompt was approved and now reuses the production `NoteRepairProblemDialog`
  (HS2-W3SJDZ). The highlighted preview is an approved fixed synthetic fixture pending implementation (HS2-P4ZW5Q).
- `NoteRepairProblemDialog` — **demo built**: the pre-conversation note repair prompt.
  It uses the approved presets, multiline details, Cancel and a Continue action enabled
  when the draft describes a problem.

- `NoteMetadataDialog` — **demo built** for explicit stored-note type, timeline
  summary, and confidence correction (HS2-Q0GWXT).
  In reader mode, regular/status notes remain directly editable, while feedback-needed
  and feedback-draft notes always render their Respond/Submit editor style. Each uppercase
  `CHOICE` block in a feedback-needed note (several per note, HS2-83YCDP) becomes Markdown-capable Kerf multi-select
  `ContentItem` rows in a labeled `List` grid (HS2-3XV34B; no app choice CSS); an option with
  details stacks its label and a `size="small"` `MarkdownPreview` of the details in a `List`
  inside the row (HS2-EWF0FT); they
  support platform-additive and Shift-range selection, and coexist with inline and freeform replies. Hover/focus
  reveals an explicit Edit action in both inspector and reader, while
  the inspector toolbar provides the single Reader entry point from every inspector tab.
  Its layout follows a 16px card inset, 8px region rhythm, and 4px connected-cluster
  rhythm; the compact Activity variant uses 8px block / 16px inline insets. Rich
  Markdown choices remain an app-specific zero-or-multi-selection surface rather than an
  exclusive-choice `TabBar` or `Select`; control targets and indicators retain explicit
  geometry (HS2-4Y6SM9).
- `AIContentLabel` — **built** as the shared persistent attribution and limitations cue
  for AI-authored notes, conversation responses, and narration. The factual tool name
  and “may contain errors” text are included in the containing artifact's accessible
  name. Its optional thumbs feedback uses consequence language and is only exposed by
  production compositions that have a selected ticket where feedback can be persisted
  as an ordinary note; it is never a browser-only rating counter.
  `tone="inherit"` takes the surrounding heading color (the AIConversation message
  header) instead of the default quiet secondary color; the `AIContentLabel` UX demo
  shows both tones with and without feedback (HS2-7RY5GK). Attribution uses Kerf's
  inline `Text` variant so it remains valid inside a heading or note footer while the
  consequence-labeled feedback buttons retain their original actions (HS2-KEHG7H).
- `RegularNote`
- `StatusNote`
- `FeedbackNeededNote`
- `FeedbackDraftEditor`
- `ActivityTimeline`
- `ActivityTimelineEntry`
- `NoteComposer` — **demo built** as the shared controlled create/cancel surface used
  by both TicketInspector and TicketReader. Provider note capabilities gate create,
  edit, and delete independently; deletion is an explicit provider operation.
- `NoteEditor`
- `NoteReaderButton`

Activity notes are durable ticket history and appear in both the complete Notes list
and the compact Timeline index. NoteCard's quieter Activity presentation differentiates
them without hiding their full Markdown body. Timeline uses an optional durable summary
headline and never repeats the body; older notes fall back to a deterministic bounded
first line. The separate rich AI activity stream can
feed a live timeline and, under HS2-3GRNZW, later propose distilled activity notes;
the two sources must remain visually and semantically distinguishable. Status-change
activity uses a concise past-tense action in the timeline (for example `Completed`,
`Moved to backlog`, or `Moved out of backlog`), while the durable note keeps the complete
from/to transition for history and auditing.
Native rich-event wiring remains tracked by HS2-SW655F.

The inspector's segmented tabs own the one-rem gap below the control. The scrolling tab
content starts with zero top padding and keeps its side/bottom inset, preventing the tabs
and content container from stacking duplicate vertical space.

### 4.6 Deliberate HS1 detail-panel parity

The HS1 detail panel was reviewed before defining the HS2 inspector. HS2 currently
retains category, priority, status, Up Next, title and identity, rendered/click-to-edit
Markdown details, blocked reason, tags, attachments, notes, and provider/update
provenance. Timeline and attachments move to dedicated tabs so the narrow Info view
stays readable; the reader dialog exposes those same tabs at a comfortable width.

Attachment actions and note composition/edit/delete are shipped with provider-capability gating and shared
Inspector/Reader state. Telemetry and review
proof are deliberately not generic always-visible fields: they will appear as
capability-aware sections when their underlying features and data contracts land.

## 5. AI drive, attention, and commands

### 5.1 Drive status — feature floor

- `ToolConnectionIndicator`
- `BusyIndicator`
- `ConnectionCountBadge`
- `DriveLauncher`
- `DriveSessionMenu`
- `StopDriveDialog`
- `DriveOutcomeNotice`

### 5.2 Permission flow — feature floor

- `PermissionRequestCard` — shared list/popup presentation with project identity,
  operation details when non-empty (no blank framed details box), optional visible-time
  automation countdown rendered flat and vertically aligned with the decision buttons,
  an icon-only Lucide pause action with an outcome-specific accessible tooltip, and
  capability-aware Ignore/Deny/Always Allow/Allow Once actions. The one-second timer
  updates only its own text node so settings popups retain identity and open state;
  stopping it removes the complete automation presentation and leaves the request pending.
  Its UX demo settings preview popup/list presentations; pending, resolving, failed,
  disconnected, allowed, denied, and externally resolved states; command/edit/read/
  detail-free tool requests, plus a command with two synthetic secret-span suggestions
  (HS2-9TA5HH); allow/deny/no countdown; optional explanation; and the
  Always Allow capability, with a live 13-second countdown that reaches zero and resets
  for continued review, plus a complete settings reset round trip. The card's own actions
  work locally in the demo (HS2-RCVZZ9): Deny and Allow Once answer into history and set
  the State control; Allow This AI Session and Always Allow open their confirmation, with
  Back returning; Ignore and Pause Notifications close the popup and pause its countdown,
  and a line under the example reports the effect the shipped app would have. The
  confirmation's pattern editor works through the card's exported preview helpers that
  production also calls (HS2-9TA5HH): Rule type starts from the action (a regex escaped and
  anchored), Use/Remove rewrites the pattern for each secret span, typing edits it, and
  Replace selected text with `{{token}}` swaps the selection; the confirmed answer's report
  names the remembered pattern.
- `PermissionRequestPopup` — non-modal presentation of the shared request card. Its `layer`
  variant anchors it to its host's top-right corner (`inline`), places it in its host's layout so
  the host positions it (`flow`, the AI conversation's sidecar), or lifts it into the browser
  top layer (`top`, the shell popup). The top layer uses `NotificationCard`'s `popup-contained`
  elevation so its scrolling dialog paints the rounded outer shadow. The UX demo previews all three. The `flow` layer sizes to
  its host's content box (`min(704px, 100%)`), does not clip the card's shadow, and never takes
  the corner or phone placement. The phone placement (pinned 8px from both viewport edges at
  672px and below) applies only to `inline` and `top`. So the host's padding alone sets a `flow`
  popup's insets. The standalone conversation docks its card as the bottom sheet's Kerf
  `DialogSurface` `companion` (KF-CZDFYS, HS2-AP142N), using the popup's `docked` layer: Kerf
  places the card above the centered sheet at the sheet's width with an 8px gap, draws its
  raised frame (the notification card adds none), keeps it first in the dialog's modal scope,
  and gives the sheet's height cap and resize ceiling up to the card's measured height. A press
  in the gap is a backdrop press; one inside the card is not. The sheet takes the room back
  when the card leaves (HS2-YP9WXV). No app CSS positions the card or sizes the sheet. Longer
  cards scroll in the companion past half the space above the sheet. The active request is never
  duplicated in the transcript, and chat controls remain hit-testable (HS2-VBG6W5). An
  ignored prompt keeps an answerable card in that same sidecar until it is resolved. The
  older foreground layer remains available to other `AIConversation` compositions, but the
  shipped standalone chat no longer uses it for permission requests.
  For the shell's `top` layer, the transparent dialog owns short-viewport scrolling and reserves
  inner space around the card, so its elevation shadow is not cut at the dialog edge (HS2-Q3R273).
- `PermissionSummary`
- `PermissionDetailDisclosure`
- allow/deny/session-scope actions
- timeout, already-answered, disconnected, and competing-client states

### 5.3 Custom commands — built

- `CommandNavigation` groups locally configured commands and projects running state
  from the server event stream. A normal activation starts the command; activating a
  running command opens an explicit stop confirmation. Each named group is an accessible
  independent disclosure whose per-project collapsed state survives reload; ungrouped
  commands remain directly visible, and the outer Project Commands disclosure still
  controls the entire section (HS2-J963JF).
- For program commands on a Job-capable server, running feedback and the most recent
  retained outcome come from the owned Job with the command's derived key (HS2-YT619Z).
  A press-and-hold selects that Job into the existing Job Inspector, which owns its
  bounded output disclosure, status, exit outcome and cancel action. Clicking the
  active program asks the existing `ConfirmationDialog` and cancels that exact Job.
  Shell and AI commands hold to open their launch history. Older servers without a
  command Job key keep the previous program output dialog. The hover title exposes
  the latest outcome without adding permanent sidebar chrome.
- A context or overflow menu owns alternate actions: “Run in new terminal” for shell
  commands and capability-aware “Create task from command” for AI commands. These do not
  replace the history gesture (HS2-NT3F3Q).
- `CommandRunDialog` owns shell/AI launch history and the compatible output and cancellation
  presentation for older program-command servers. Its legacy output and stop presentations
  use Kerf `DialogSurface size="small"` (comfortable body and footer insets), each
  keyed separately so a morph never reuses one dialog's host for the other (HS2-Z7C27E). The app
  mounts the dialog while a command dialog is selected; there is no `showModal` call. The run
  output dialog is dismissed through the Kerf header close or Escape; the stop confirmation
  carries a footer `Row` with Keep running and Stop command. A captured `kui-request-close` clears
  the command dialog state (HS2-BH7NZ4). Completion and stop changes arrive through the existing long poll; the
  client never interval-polls. The component CSS owns only the bounded, scrolling
  `command-run-dialog__output` log, and action icons are sized through the `LucideIcon` `size`
  prop (HS2-29Q3XG). The `/ux-demo` entry exposes legacy Run Output and Stop Confirmation
  for older servers, and Launch History, through its Presentation setting. Each swap remounts the open dialog, and an Open dialog
  stage action remounts it after Close, Escape, Keep running, or Stop command, which the demo
  reports as fixture events (HS2-CWWX7S).
- `CommandSettingsEditor` (Project Settings → Commands) is an HS1-style WYSIWYG editor:
  a sidebar-aligned grouped list of command rows (drag handle, colored icon, name, type)
  whose group headers come from each command's `group`, with ungrouped commands at the top. Each
  group header is a Kerf `ListHeader`, and an empty group's delete is its logical-end action. The
  editor heading is a wrapping Kerf `Toolbar` (HS2-7BBRJT, HS2-EBY4E3). The rows stay app-owned until
  Kerf rows support drag-to-reorder states (KF-HWYE11) and a trailing menu (KF-VWTCYB).
  Rows reorder by pointer drag-and-drop within and across groups (dropping into another
  group changes membership); there are no up/down arrows. Rows are multi-selectable —
  click to select, Cmd/Ctrl-click to toggle a row, Shift-click to select a range — and
  dragging any row of the selection moves the whole selection together as one block,
  preserving relative order and adopting the drop target's group (HS2-VJYQHG). Each row
  exposes an overflow "…" menu — also opened by right-click — with Edit and Delete, and
  AI commands add Schedule… or Manage Schedule… there (HS2-17663F), drawn with the Lucide
  `calendar-clock` icon beside Edit's `pencil` and Delete's `trash-2` (HS2-W3ZXHK). A scheduled row shows its
  cadence, pause state, and next run. The modal schedule form uses Kerf `DialogSurface`, `Form`,
  `RadioGroup`, `Select`, `TextField`, `Grid`, and `StateBanner`; it previews the next three local
  occurrences through the server's recurrence engine before saving. The form supports one-time,
  daily, weekly, monthly, yearly, and selected-date rules, an explicit time zone, exceptions,
  pause/resume, and the three ticket/AI-session actions. Its Action defaults to **Use Command
  Default (…)**, which names the action it inherits; an AI command's own editor carries the same
  Kerf `Select` as **Action**, whose first choice keeps the legacy click (HS2-17Y2EC), followed by a
  Kerf `Select`, **Auto-Cleanup** (None, Archive, Delete; HS2-27C161), and a Kerf `Switch`,
  **Show in sidebar while scheduled**, off by default (HS2-MA31ZN). A skipped
  occurrence links to the outstanding ticket for that command. Shell and program schedules remain HS2-8J7ZRF.
  The list still permits
  double-clicking a row edits it. The page actions are pills in the workspace action zone where ticket views put
  New ticket… (the project tab bar's far edge, or the narrow page header): a secondary outlined
  "Add group…" and the brand-filled primary "Add command…", shortened to "Group…" and "Command…" in the
  narrow header (HS2-JSSMFY, HS2-YKB7HS). "Add group…" appends an empty group (droppable, with a delete button
  while empty). Groups are kept until deleted (HS2-EZ5KMC): an added group, and any group whose last command
  is deleted or dragged elsewhere, stays in the list as an empty, droppable group, saved immediately to the
  project's machine-local `command_groups` setting beside `commands`, so it survives a reload; only its
  delete button removes it. Editing — or adding — a command opens a native "Edit command" popover
  dialog holding the typed detail form — Button label, Type, the Program `{program,args}` /
  Shell / AI-prompt fields, an optional confirmation message, the color-swatch picker, and
  a searchable Lucide-icon picker — with Done in the dialog toolbar. Kerf `TextField` owns the
  single-line and multiline labels and hints, Type is a Kerf `Select`, and
  Kerf `Grid` (label beside type, collapsing to one column in a narrow dialog) and `List` lay them
  out, so the editor owns no field CSS (HS2-WNXRG3). The identifier (auto-generated),
  group (set by drag-and-drop), and working directory (always the project root; users `cd`
  within shell commands) are intentionally not shown. The color palette's neutral slot is
  "Transparent": a command with that color (or none) renders with no background fill and the
  default button styling, in the editor list and the sidebar alike. In the sidebar a transparent
  row still spans the same horizontal extent as the filled rows, so it is never inset from them
  (HS2-F9JKMJ); the ProjectSidebar demo includes one. Field edits,
  reorders, and deletes autosave to a project-scoped draft on a debounce (no explicit Save
  button), surfacing a status line and validation errors. AI commands additionally use the
  shared Provider/Model/Effort submenus: **Project Default** stores no override, while an
  explicit provider/model/compatible-effort selection (including an exact-id `Other…` model)
  persists with the command and is sent with its `$hotsheet` notification. The popover dialog only takes its
  flex layout while open (`:popover-open`) so a closed, empty dialog stays UA-hidden rather
  than painting a stray strip. Named AI prompts use the same safe contract by invoking an
  appropriate configured CLI command. The retired worker target picker is deliberately
  absent; drive targeting remains a separate control (HS2-656XJ2, HS2-D9JBXT).
- `LucideIconPicker` (`components/lucide-icon-picker.tsx`) is the reusable searchable icon
  picker used for the command's Button icon. A search field sits above a grid: with no query
  it shows a curated set of bundled "popular" icons (`components/lucide-popular.ts`, always in
  the main bundle so defaults and legacy command icons render synchronously); typing a query
  searches the full Lucide catalog, which is lazy-loaded as a separate chunk on first use
  (`lucide-catalog.ts`, `loadLucideCatalog()`), so any of the ~2000 icons can be assigned. The
  host owns state: it passes the current icon name and query and wires the search input
  (`name="command-icon-search"`) and Kerf `ChoiceChips presentation="icons"` native radio
  `change` events (`data-action="select-command-icon"`) through delegation. The compact
  36px grid, selected state, focus, and scrolling cap belong to Kerf (HS2-XA11C3).
  `components/command-icon.ts`
  (`resolveCommandIcon`) maps a stored icon to a renderable node — resolving legacy keys
  (`test`→`test-tube-2`, `build`→`hammer`) and falling back to a default until the catalog
  loads — and the sidebar/editor read `lucideCatalogVersion` so custom icons appear once the
  catalog is ready (HS2-5VSNV3).

### 5.4 Notifications — presentation begins at feature floor

- `ToastRegion` and `Toast`
- `NotificationBell`
- `NotificationCenter` — pending requests followed by newest-first resolution history;
  externally resolved requests remain visible with a neutral outcome message. The canonical
  12px card gap applies within each group and between pending requests and history
  (HS2-D38KZF). `inset="page"` (default) pads it as a centered workspace page; `inset="flush"`
  drops that padding where the host already insets content, as the ticket rail's list
  does (HS2-8FS5BJ). Its UX demo answers a pending request into the top of history,
  confirms remembered scopes first with the same working pattern editor (HS2-9TA5HH), marks
  an ignored request without removing it, and Reset restores the fixture queue (HS2-RCVZZ9)
- `AttentionBadge`
- `NativeNotificationRouter`
- `NotificationPreferences`

Off-server/mobile push remains a later transport; clients consume the same normalized
notification model.

## 6. Bottom drawer and terminals

### 6.1 `BottomDrawer` — production built

- `DrawerTabBar`
- `TabBarItem` / `DrawerTab` — shared with project tabs; close action precedes the label,
  supports leading/trailing icons, participates in sequential Tab order whether selected or
  not, supports arrow/Home/End navigation and Delete/Backspace closing, and exposes the same
  close/others/directional/all menu
- `AddDrawerTabButton`
- `DrawerVisibilityButton`
- `DrawerResizeHandle`
- tab kinds: terminal first; activity, command output, or other tools may follow

The shipped terminal drawer is the Workbench's bottom drawer (center column only) with a
compact grid/terminal tab rail, explicit new-terminal action, hidden-session recovery,
persisted 228 px-to-workspace-boundary height, Kerf-managed fade/slide collapse, popup
overflow, and a safe-area-positioned floating restore button when collapsed. The
splitter resists below 228 px and treats a continued 48 px overshoot as an intentional collapse.
The rail follows Kerf's canonical spacing relationships: 8 px within its toolbar groups and
terminal inset, 4 px for the tab-strip focus gutter and icon-label air, and no gap between the
connected rows in its create menu (HS2-4Y6SM9).
When the tab strip overflows (for example at a 390 px phone width), its Kerf `TabBar`
scrolls horizontally beside the fixed Project grid control in its leading zone (Kerf beta.123
removed pinned tabs, `KF-K6GKN3`, HS2-T8SPNP). The trailing tab, Project grid control,
and creation action remain reachable. The strip scrolls freely without whole-tab snapping
(maintainer, HS2-6CY096; it retires HS2-3P7TZV's snap and its end room).
On mobile, focusing the active dedicated xterm temporarily replaces that drawer chrome with a
full visual-viewport terminal and one Exit pill. The terminal tracks the visual viewport's
offset and height while the software keyboard opens, so it never extends underneath the keyboard.
Explicit Exit restores the selected terminal tab; desktop transitions, drawer hiding, and terminal
replacement clear the ephemeral mode rather than restoring it later (HS2-GMTQZM).
Terminal tabs can be pointer-dragged into a new same-project order, which survives session
list refreshes for the current client lifetime. Grid and
dedicated tabs attach viewports to existing sessions; only the plus action creates a PTY.
Activity and command-output tab kinds remain later extensions.

### 6.2 `TerminalPane` — desktop feature

- `TerminalSessionHeader`
- `TerminalViewport`
- `TerminalStatusLine`
- `TerminalSearch`
- `TerminalActions` — focus, stop/close, delete, overflow
- `TerminalSizeMismatchNotice` — actual PTY dimensions, driving viewport, and
  “resize to this screen” action
- `TerminalViewportClaim` behavior — focus, visibility, size, heartbeat, and lease
- letterbox, scale-to-fit, readable-floor, and scroll presentation states
- `TerminalGrid` and `MagnifiedTerminal` shared by the project drawer and global dashboard

The browser mock should simulate output, focus ownership, resize arbitration, session
completion, and disconnection without spawning a PTY.

### 6.3 `TerminalGrid` and `TerminalDashboard` — desktop feature

The project bottom drawer and global Terminals screen share one tile-grid contract. The
drawer keeps its compact tab rail above the grid; the global screen removes the project
sidebar and ticket inspector, keeps the project-tab strip for navigation, and groups live
terminal tiles in one ungrouped flow. Visibility lives in the main toolbar, while zoom remains anchored to the grid's bottom
right corner. Each tile has a 4:3 preview, terminal and project identity,
busy/idle/exited state, and pending-attention treatment. An empty project is omitted from
the global grid unless it is the only available project, in which case the screen explains
how to create or open a terminal.
The grid leaves the Workbench main pane surface visible; each tile supplies its own frame and
preview surface, without another panel behind the group (HS2-TGRCRN).

Styling ownership (HS2-DR549A):

- **Drawer layout.** The dashboard styles its own `drawer` layout (`layoutMode="drawer"`) with a tighter
  top inset. That layout anchors the zoom toolbar at the drawer's edge, which the Workbench has
  already padded by the home-indicator inset. The drawer never reaches into the dashboard.
- **Buttons.** Only the tile's own footer actions get app button chrome. The zoom toolbar's and
  key bar's Kerf control groups own their buttons, including a disabled zoom button's not-allowed
  cursor, dimming, and absent hover chrome (KF-FTADQT, adopted in HS2-T44PFW).
- **Visibility Select.** It uses Kerf's `toolbar-borderless` compact presentation, with a
  group-owned focus ring. A Kerf `Row` hosts the visibility controls beside the workspace header
  actions (HS2-1Q6GER). Kerf `Select.maxTriggerWidth` bounds the selected group without a width
  wrapper (`KF-DQANHZ`); a solid warning Kerf `Badge` sits at the visibility button's corner and
  reports the active group's hidden count (`KF-WT2EMZ`, HS2-9J6MYJ).
- **Empty, loading, and message copy.** A filled, centered Kerf `List` of `Text` (HS2-1Q6GER)
  gathers the title and copy in its middle (`KF-3ZJ9PF`, HS2-BH7NZ4). It has no icon slot, so a
  short (about 100px) drawer grid never clips the title. Loading and message copy is a polite
  status region. The `/ux-demo` entry exposes the empty, loading, message, and short-drawer states.
- **`TerminalSession`.** `TerminalDashboard` renders and styles it; `TerminalDrawer` composes it
  with props only (HS2-YNW0B3). `mobile` (the app's phone layout) clips its scaled xterm, and
  `focus` (drawer focus mode) drops the viewport's `--kui-space-xs` inset so the terminal fills
  the focused surface edge to edge. Its dedicated rules follow the shared viewport rules so they
  win in every connection state.
- **Tile and tab copy.** Kerf `Text` renders the terminal's progress and the scaled workspace chat
  preview's heading and summary; the native tile identity button keeps its desktop and phone
  layout. Drawer status glyphs put accessible names and hover titles directly on Kerf
  `LucideIcon`, with Kerf `Row` aligning connection and busy icons (`KF-2V9XJQ`, HS2-9J6MYJ).
  The workspace chat preview retains its fixed natural canvas and scale.
- **`TerminalPreview`.** The live, non-interactive scaled terminal preview fills its positioned
  container and owns its frame, 1280×768 scaled canvas, and connecting fallback, which hides once
  the viewport connects or reconnects (HS2-148B5C). Containers tune only its public tokens:
  `--terminal-preview-inset` (frame inset, default `--kui-space-l`) and
  `--terminal-preview-radius` (frame radius, default `--wa-border-radius-m`). `ProjectCloseDialog`
  composes it and narrows the inset to `--kui-space-m` on phones; its UX demo now switches between
  the chat and terminal previews. Its canvas takes the dashboard tile's preview-scale contract:
  every `scaled-preview` viewport, with or without the dashboard's 80×24 grid policy, is scaled by
  `terminalPreviewScale(frame)` (exposed as `data-preview-scale`) in both the live and static
  runtimes, so all lines fit inside the frame at every width instead of a native-size crop
  (HS2-S7E53Q). The preview stays non-claiming, so a borrowed terminal keeps its PTY geometry.
  Its local grid mirrors that geometry at a legible density (HS2-XHBDRV): a viewport without a
  grid policy renders at the dashboard font (`data-font-size="24"`), starts on the dashboard
  tile's 80×24 grid, and adopts each `pty_size` the server reports, so the borrowed terminal's
  output never rewraps. The server reports the applied `pty_size` right after the attach replay
  (HS2-7Y1BQ2), so a preview of a stable-size PTY adopts its real grid without any resize; the
  80×24 fallback shows only until that first frame arrives. The grid is physically scaled, top-left anchored, to fill the 1280×768
  canvas before the canvas takes the frame's preview scale. Its heartbeat claims report only that
  mirrored size, without focus or interaction. Rendered rows are about 12 px at a 1280 px
  viewport and about 7 px at 390 px (previously about 3 px), which matches the mobile drawer
  terminal's default 80-column density. At phone width the preview stays a faithful mirror of the
  full PTY grid and never crops rows or columns (HS2-XTZ740). A recent-rows crop gains at most
  about 25% there (the 5:3 canvas is height-bound in the phone frame), while it hides part of the
  screen. A column crop would truncate the lines of a terminal the preview may not resize. The
  live screen is already the most recent output, and a phone-driven PTY already takes the mobile
  column setting (HS2-WMN626). At phone width the frame now takes the 5:3 canvas aspect: the
  resource list shrinks to its rows (capped at 160px, then scrolls), the preview section's content
  box (equal to the frame, since its padding matches `--terminal-preview-inset`) has
  `aspect-ratio: 5 / 3`, and the dialog panel keeps an 8px viewport gutter instead of Web
  Awesome's 80% height cap so the consequences and actions still fit unscrolled. An 80x24 grid
  becomes nearly width-bound (about 96% of the frame width; its own aspect is about 1.6) and its
  rows grow from about 6.7 px to about 8 px (HS2-28EVHV). A mirroring preview then publishes its
  rendered grid's own aspect (the untransformed `.xterm-screen` width / height) as the
  `--terminal-preview-grid-aspect` custom property on its positioned container, plus
  `data-grid-aspect` on the preview root, and fits its grid's canvas footprint (not the whole
  1280×768 canvas, whose empty margin the frame clips) to the frame (HS2-RBS46R). The phone
  dialog's frame takes `aspect-ratio: var(--terminal-preview-grid-aspect, 5 / 3)`, capped at
  224px tall so an unusually tall PTY stays a full, height-bound mirror without pushing the actions
  off screen. Any PTY size therefore fills the frame on both axes: an 80x24 grid fills about
  99.8% of the phone frame width with rows of about 8.3 px, and at 1280 it reaches the frame's
  bound axis exactly. The dashboard tile's 80×24 policy keeps the plain canvas contract.

Grid scale is a discrete fit count controlled by icon-only minus/plus buttons with visible
tooltip and accessible names. Plus zooms in (fewer terminals on the controlling axis);
minus zooms out (more terminals). The active count is announced as “N across” or “N high”:
the visibility-group label select constrains its menu to its compact trigger width so its
popup remains wholly inside the viewport.

- when the grid container is taller than 600 px, scale means how many terminal tiles fit
  across the available content width, preserving HS1's integer 1–10 column model;
- when its height is 600 px or less, scale means how many terminal tiles fit in the
  available content height, clamped to 1–3. Tiles then continue in additional horizontally
  scrollable columns rather than shrinking below the chosen height;
- the width and height modes retain independent values (defaults: 4 across and 2 high), so
  crossing the 600 px boundary does not destroy the user's prior scale on either side;
- the exact 600 px boundary uses height mode. Resize observation recomputes geometry but
  does not change either stored count. Minus/plus disable at the active range limit.

The bottom drawer specializes that scale: it always offers levels 1–3. Level 1 is one
full-height row (never shorter than 160 px) with additional terminals flowing horizontally.
Levels 2 and 3 are columns across the drawer width, wrap left-to-right, and overflow
vertically. Layout math treats a drawer narrower than 240 px as 240 px. During a held
splitter gesture, existing dedicated and grid terminal geometry remains frozen; xterm fit,
tile recomputation, and PTY size claims happen once after pointer release.

At every scale, lightweight dashboard previews are keyboard-focusable and non-interactive: each
xterm retains a fixed 1280×768 natural geometry and is uniformly scaled into the tile. A tile
hosting the shared live drawer emulator instead fits and claims a usable PTY grid; very small
tiles mirror the existing grid. This keeps the preview, inset frame, and unused terminal area on the terminal
background color. Only the terminal viewport follows that 5:3 aspect; the borderless tile card adds its
measured spacing-token inset and footer height outside the viewport. `FixedAspectTerminalCard`
owns this structure for both grid-preview and magnified-interactive variants. Its footer is a Kerf
footer `Toolbar` inside an app-owned slot that holds the fixed footer band (HS2-XHA5QA). The leading
zone holds the state, the identity, and the progress, and it truncates first. The trailing zone holds
one borderless `ToolbarControlGroup` of native icon actions: compact 32px controls on cards, and 40px
touch targets in the phone toolbar, whose Close action leads in its own group. The slot sizes the
toolbar only through `--kui-toolbar-group-size`, `--kui-toolbar-inset`, and `--kui-toolbar-gap`. It withholds the
xterm surface until bounded font-metric fitting is stable, so transitions do not expose each
intermediate fitting pass. A plain activation
magnifies and focuses an interactive copy in place over the same grid. During magnification,
the matching grid card keeps its geometry and terminal-background fill but unmounts its preview
xterm and viewer, leaving the fitted magnified viewport as the terminal's only local sizing
claimant. Clicking the surrounding overlay or pressing Escape restores and remounts the 80×24
grid preview. Interactive magnified and dedicated variants
turn current, legacy, and project-qualified ticket references in xterm's parsed buffer into
pointer-underlined links that open the stacked ticket reader. Selecting text within a link
keeps the reader closed; clicking after clearing selection opens it normally. Preview tiles remain inert, and
the interactive magnified font fits without a CSS transform so link hit-testing and ordinary
terminal selection stay on the rendered cells (HS2-2DW829). A double
activation, or Open from the tile's shared ListItem-based context menu, jumps to that
project and selects the terminal in a maximized drawer. The same context menu offers Hide
Terminal. A permanent Lucide ellipsis footer button opens the same shared Open/Hide menu as
right-click. These actions must never spawn a
second PTY. The eye opens `TerminalVisibilityDialog`, built from the shared dialog, Select,
ListHeader, and ListItem vocabulary. Adding prompts for the name before creation; pill tabs
select groups and named-tab context menus rename or delete them, while Default has no context
menu. Rows include both terminals and AI chats with their existing stable visibility keys.
Three equal-width Kerf toggle buttons—Terminals, AI Shells, and AI Chats—set the active
workspace group's persisted type visibility (HS2-1HAFAE). The group tabs and type controls
stay above the list's divider while only the workspace rows scroll (HS2-AEM9P5, HS2-220DT0).
Each off type disappears from both the dialog list and dashboard. Hide listed / Show listed change only listed
rows, with disabled bulk actions when every type is off. The footer shows a scroll-state
divider while more workspace rows remain below the viewport (HS2-ZKD0FZ). Switching groups
restores each group's type choices, and reopening keeps them. Web Browsers has no control pending
HS2-7VS6SF. Creation kind is immutable server/broker metadata, with shell
fallback for legacy payloads (HS2-SE3RVM). An
adjacent compact label Select switches immediately, while an eye badge reports the active
group's hidden count. The project drawer always shows its local terminals and exposes no
visibility controls. Its UX demo initially presents an explicit Manage Workspace Visibility button;
the dialog opens only after activation and can be dismissed and reopened repeatedly.
New terminals and AI chats appear in Default and begin hidden in named groups. Visibility and grouping
changes never destroy sessions. The focused magnified or drawer consumer
must reclaim its fitted dimensions after leaving the dashboard. Focus, resize claims,
attention, and selection survive layout and scale changes. Magnification promotes the terminal
workspace above neighboring shell dividers and disables its enclosing focus outline without a
transition, preventing sidebar chrome from crossing the dimmed modal. Fixed dashboard consumers
also discard only an exact leading reverse-video zsh partial-line marker from each connection's
initial replay; normal `%` content and project-drawer streams remain byte-for-byte intact.

The operations sidebar separates its aggregate `All projects` summary from individual projects
with an inset divider and normalizes all displayed completion trends to the aggregate maximum.
Each individual project layers the aligned aggregate trend as wider neutral-gray bars behind its
brand-blue bars; the aggregate row itself remains the only green chart and has no redundant layer.
The aligned-series aggregation and explicit chart-domain contract are reusable for future
cross-project statistics. During remembered-project startup, the AppShell and terminal drawer remain
unmounted behind one stable restoration status until the active project's tickets, visible terminal
resources, and the bounded retry pass are ready, then healthy tabs and red error tabs appear together without a mixed intermediate layout.
Selecting an error tab uses the shared `EmptyState` primitive for exact failure context, recovery
guidance, and retry without pretending the unavailable checkout has live sidebar or inspector data.

`FixedAspectTerminalCard` is also a first-class UX catalog entry. Its catalog page renders
every supported public variant with the real xterm frontend — grid preview, magnified, and the
phone magnified variant (`mobile` prop, `data-mobile-chrome`) with its top toolbar and with the
keyboard presented (toolbar hidden; HS2-WMN626) — a deterministic ANSI fixture whose
reverse-video Nano bars explicitly paint all 80 terminal cells,
and representative preview-versus-magnified sizing. `TerminalDashboard` lists it as a related
component so the production composition is explicit rather than only inferable from source.
The card is self-contained (HS2-0X36TX): its `--terminal-tile-frame-inset` and
`--terminal-tile-footer-height` tokens and its preview styling hang off the `.terminal-tile` root,
so it renders the same with or without a `TerminalDashboard` around it. Its `fit` prop chooses the
sizing: `grid` (default) takes the tile size its grid sets, and `aspect` takes the container's
width and an intrinsic height with the viewport at 5:3. The catalog stage renders every variant
with `fit="aspect"` and styles only its own grid shell.
Late development-only source metadata waits for every open catalog Select or related-components
dropdown to finish closing before it rerenders the shell, so background discovery never dismisses
the popup a user is reading (HS2-S59CRP).

`TerminalTicketRail` is the dashboard's compact right-side companion. It composes the shared
content-sized project and view selectors, a rectangular full-row list/columns/notification switch (its columns view is the paged, snapping `TicketBoard` the phone uses, HS2-656Q43), the
same chip-based advanced search control used by the main workspace (placed last on its action row),
ticket list, quick-ticket launcher, and ticket inspector inside a Kerf NavStack navigation panel
(HS2-FY06N4).
The header/scroller boundary has a quiet one-pixel separator. Its launcher is the same blue pill
component used by list and column views, with the compact rail label `Ticket…` to prevent wrapping
and the launcher's own `size="compact"` (a 36px trigger) rather than a rail override. Its
notifications view asks `NotificationCenter` for `inset="flush"`. The view title is a Kerf
`Select presentation="title"` with `focusRingInset`: a 36px, flush-start trigger with its caret
beside the label and a focus ring inset so the rail's clipping ancestors never crop it
(HS2-HEYASQ, HS2-DAMHD1). The rail stylesheet styles no other component (HS2-8FS5BJ).
During a search that can widen to All Tickets, the rail shows the shared scope toolbar
over its root list or columns. In All Tickets scope, its heading replaces the view selector
with the scope title while the toolbar still offers a return to the selected view (HS2-5WXA6W).
Its inspector route is one toolbar row: Kerf's back control, the ticket number, the ticket actions,
and the rail toggle; the catalog demo pushes a ticket on a plain row click and pops on Back.
The rail remains independently resizable and hideable beside the terminal grid and is represented
directly in the UX catalog. It already composes Kerf `Toolbar`, `ToolbarControlGroup`, `ToolbarText`,
`SegmentedControl`, and `Select` primitives. Its shared `WorkspaceControls` groups fill
the center zone of a cataloged `Toolbar` through `centerAlign="stretch"` and an app-owned
wrapping container. This keeps the rail controls aligned with its left inset at wide and
narrow widths (HS2-JJ6ZE1). With search closed, the full-width view switcher has
its own row and sort, selection actions, and the search button share the next. Expanded search
stays on one row. The rail measures its controls and fills the available search slot; when they
cannot fit, view, sort, and selection actions yield to search plus More. More preserves the
view, sort, and Up Next actions (HS2-HH1F6P). The toolbar's own 8px inset and gap replace the
earlier app-owned grid (HS2-K9KWJJ, superseding the 4px connected top inset from HS2-4Y6SM9).

## 7. Overlays and shared interaction components

- `PopoverMenu`
- `ContextMenu`
- `ConfirmationDialog`
- `ErrorDialog`
- `FormDialog`
- `KeyboardShortcutHelp`
- `CommandPalette`
- `Tooltip`
- `ProgressIndicator`
- `InlineError`
- `EmptyState` — **built through `@kerfjs/ui`** with ticket-specific copy and states
- `LoadingSkeleton`
- `RelativeTime`
- `CountBadge`
- Icon-only `Button`
- `MarkdownSurface`
- `ProviderCapabilityNotice`

On the web, these should use Web Awesome Core where it supplies the needed accessible
primitive. Hot Sheet components wrap those primitives with domain behavior and stable
semantic actions; Kerf owns state and composition.

`ContentTransition` is the shared two-screen navigation primitive. It retains stable
A/B DOM sides and supports paired forward push, backward pop, crossfade, and no-motion
replacement. Inactive content is inert and hidden after the transition. Slotted `label` and
`footer` regions span their dialog slot. The `sideLayout` variant sets how each side lays out
its children: `block` (default, normal flow) or `actions`, an end-aligned, wrapping action
row with the shared extra-small gap for dialog footers. Consumers choose the variant and
never style `.content-transition__side` themselves. An action that belongs at the row's
start, such as the ticket-source setup root Cancel or Remove/Disable, sets its own
`margin-inline-end: auto` (HS2-29Q3XG). Its UX demo exposes every transition style, both
visible sides, and both side layouts (block content, action-row footer).

`FlowBackButton` is the corresponding in-content back affordance for multi-screen dialogs:
a quiet brand-colored chevron and destination label at the start of the detail screen.
Back belongs there rather than beside Cancel/Submit in the footer. Ticket-source setup and
conversation save share this visual contract; save scope pushes forward and pops backward. The
ticket-source provider form and remote-backup screen compose it through `ProviderSetupBackButton`,
so every setup dialog has one back affordance (HS2-WJ4JDW).

`AttachmentRepairDialog` (HS2-VYPTN0) opens from the ticket-store sync banner
for an oversized push rejection or an interrupted attachment repair. Kerf's
`DialogSurface` and `List` compose the source selector, mirror backup field,
reviewed attachment rows, LFS readiness checkbox, and action footer. The dialog
shows the exact reviewed source and backup path before apply. Interrupted
adoption uses the same surface with its recovery action. The `/ux-demo` entry
shows the review, explicit confirmation, blocked, and recovery states with
synthetic data.

## 8. Setup, settings, and connection management

### 8.1 Opening projects

- `AppEmptyState` presents the workspace before a project opens. `ProjectOpeningState`
  represents a checkout that is opening.
- `ProjectSourceChoiceDialog` offers local or remote projects on the desktop.
  `ProjectDialog` opens a local checkout and owns the open-project error and recovery
  states. `RemoteProjectDialog` lists the available projects on the connected server.
- `DesktopRemoteDialog` manages paired servers and discovery from the desktop.
  `RegisteredProjectsSettings` lists registered checkouts in App Settings.

### 8.2 Setup and migration

- `TicketSourceSetupDialog` and `ProviderSetupForm` handle new checkout sources and
  provider configuration. `RepositorySetup` shows recovery steps from the repository
  popover. `AiToolSettings` shows discovered tools and their setup actions.
- `Hs1MigrationDialog` and `Hs1MigrationBanner` present the existing HS1 migration flow.
  See [migration requirements](07-migration.md).
- `RemoteDevicesSettings` handles browser pairing requests and paired devices. Its
  Download Renewal… and a browser's `DeviceCertificateDialog` both compose
  `CertificatePackageDialog`, which shows a one-time `.p12` passphrase (HS2-KQ8NEP, HS2-9RNVS5).
  `DeviceCertificateBanner` shows this browser's own mTLS certificate reminder, request and
  download states (HS2-9RNVS5). `DeviceEnrollmentDialog` composes the Add Device form, one-time QR,
  passphrase, and enrollment states (HS2-KQ8NEP).
  See [remote access requirements](08-distributed-and-remote.md).

### 8.3 Settings

- `SettingsNavigation` — **production + demo built**. The sidebar lists project and
  app categories. `SettingsWorkspace` renders the chosen category in the workspace.
- `SettingsWorkspace` — **production + demo built**. Kerf `List` provides the
  centered page column and reading inset (HS2-0ZF0KS). The
  `settings-workspace` UX demo's Category setting covers every navigator category, project then
  app, in navigator order, each with its own catalog entry's synthetic fixture; a policy test
  pins the list to the navigator so a new category needs a demo fixture (HS2-ECXFFG). Its Permission automation
  setting (Off, Auto-allow, Auto-deny) shows the delay select disabled and enabled, and Reset
  returns to Ticket sources with automation off (HS2-PS9BQV). Its Keyboard category records,
  resets and resets all through `wireKeyboardSettings`, scoped to the specimen, with its own
  in-memory signals and no storage writes; Reset clears them (HS2-0DST65).
- `PermissionRulesSettings` — **production + demo built**: shows the latest three project
  answers in reverse arrival order. The exact action is a primary monospace title with no
  shaded code background; Expand action removes its two-line limit and Collapse action
  restores it. Expansion is independent of selection, transfers into the full dialog, and
  resets on dialog close or project/settings changes (HS2-Y8FYVY). Tool and lifetime use
  wrapping compact badges with explicit AI-session/restart lifetime; reach uses origin-neutral
  AI-session wording (HS2-AT46VG). The decision shield and accessible row name retain Allow status
  without redundant visible copy (HS2-R3R7JE, HS2-0HKES8).
  A Kerf dialog searches displayed action/context and loads the complete list in 100-row
  batches, with lifetime/decision filters. Users can select across batches; the row context
  menu and selected-actions toolbar menu expose Copy, Edit Match, and confirmed Delete in
  both preview and dialog. Copy joins selected exact actions in newest-first order. Edit Match
  is available for one selected answer; double-clicking a row opens the same dedicated
  controlled dialog with server validation, retained failed drafts, and busy-close
  protection (HS2-400WZZ, HS2-PMZG5Y). Selected actions also edit decisions or project-rule
  lifetimes;
  failed rows remain selected for retry (HS2-JNHAYB, HS2-16XPHH, HS2-C057G5).
  Keyed fingerprints remain internal edit/revoke identities. The displayed rules aggregate
  matching checkout and linked-store namespaces; that does not make each approval
  checkout-wide (see [05 §5.7](05-ai-tool-plugins.md#57-permissions--user-prompts-permission-checks-and-other-prompts)).
- Project settings include `TicketSourcesSettings`, `AiToolSettings`, `GuidanceSettings`,
  `DevelopmentStrategySettings`, and `OrchestrationSettings`. Lifecycle uses
  `TrashSettings`. The Terminals category shows the shell-history preference.
  `SettingScopeControl` presents setting provenance and scope where supported.
- App settings include `FeatureSettings`, `RegisteredProjectsSettings`,
  `RemoteDevicesSettings`, `NotificationSettings`, and `TerminalMemorySettings`.
- `ProviderIcon` — **production + demo built** (HS2-PK8THJ). The ticket-source setup
  dialog, provider setup form, and Accounts settings use its GitHub, GitLab, and Jira marks.
  `size="m"` (default) follows the surrounding font size (1em); `size="l"` is the fixed 24px
  identity mark on the Accounts card header. The icon owns its size and has no border or padding.
  The `provider-icon` UX demo shows every kind at both sizes.
- `KeyboardSettings` — **production + demo built** (HS2-QT6PGR, HS2-60YA8A): App Settings →
  Keyboard. Both the app and the `keyboard-settings` UX demo drive it through
  `wireKeyboardSettings` (`components/keyboard-settings-interactions.ts`). The demo owns its own
  signals and saves nothing; its settings switch the Apple (⌘) or Windows and Linux (Ctrl)
  projection and offer a conflicting starting binding, and its event line reports record,
  modifier-only waiting, commit, cancel, and reset.
- `StandbySettings` — **production + demo built** (HS2-EQVZTZ). App Settings → General → Standby. A Kerf
  `Switch` turns idle entry on or off and a `Select` picks the idle threshold (presets plus any
  value set from the CLI); both save at once to the machine-wide `PUT /standby-settings`.
- `HostDiskSettings` — **production + demo built** (HS2-KBVZV1). App Settings →
  General → Host health disks. A static `ListItem` per disk in a Kerf grouped `List`
  (HS2-5F2DF7): the disk's name leads with its mount, size, and state as the description, and a
  Forget `Button` (for a disconnected or added disk) and then a Monitor `Switch` with a hidden label
  (the store's disk on and disabled) trail. The workspace toolbar's **Add Disk…** pill (compact
  **Disk…**, `TicketViewAction` kind `add-host-disk`) opens `AddHostDiskDialog`; the section has no
  add button of its own (HS2-3QWC22, the HS2-JK2XD0 add-pill decision).
- `AddHostDiskDialog` — **production + demo built** (HS2-KBVZV1). A Kerf
  `DialogSurface` with one path `TextField`; a refused path keeps the dialog and shows the reason in a
  danger `StateBanner`. Cancel, Escape, and the close button clear its state.
- `ThemePicker` — **production + demo built** (HS2-EFTHS6). App Settings →
  General → Theme. Auto (default), Light, and Dark tiles, each a stylized Hot Sheet window in that
  scheme (`theme-tile-art.tsx`), drawn as Kerf `RadioGroup presentation="tiles"` previews (KF-C29WJ9,
  HS2-VW7JVV) with no app CSS; the choice pins `.kui-light` / `.kui-dark` on the document root and is
  stored per browser in `hotsheet.theme`.

## 9. Major workspace surfaces

- `TerminalDashboard` — interaction contract settled in §6.3; the global screen,
  responsive controls, shared interactive WebSocket/xterm viewport, and project drawer
  composition are built.
- `StatsDashboard` — **production + demo built**. Project and cross-project Stats share
  the dashboard for ticket flow and usage.
- `SavedViewDialog` — **production + demo built**. It edits the query for a saved view using the
  same expression grammar used in workspace search.
- `AnnouncerOverlay` — **production + demo built**. The Announcer controller opens the
  reel and drives narration and its playback controls.

Reserved component names for **planned** surfaces include `PrintPreview`,
`CrossServerWorkspace`, `FileViewerLauncher`, and `DiffReviewLauncher`.

## 10. `/ux-demo` catalog and mock support

`/ux-demo` renders the real web client's production components on both development
and production hosts (HS2-EF4BGZ). The development Hono route uses Vite on loopback.
The production host serves the built application document, which loads the catalog
as a separate on-demand chunk. The initial shell
uses `@kerfjs/ui/catalog`: `Catalog` owns its responsive sidebar, titled detail canvas,
footer/status surface, related-component menu, and its theme, contrast, reduced-motion,
preview-background, and collapse controls. `wireCatalog` connects these controls to the
app. The app's `selectDemo` writes `?component=` through one `replaceState`, with no new
Back/Forward entry. The app leaves Kerf's `urlParam` unset so rapid selections stay within
WebKit's history update limit (HS2-Y45SRZ). The nested Hot
Sheet inventory is flattened into path-labelled Kerf sections; phase, implementation,
and dependency metadata remain visible as tags and native related menus. Kerf beta.82
keeps the `SearchField` filter in the fixed sidebar header while entries scroll;
its conditional Clear filter button clears the query and returns focus to the field.
Filtering still matches entry and section names without regard to case, and rerenders
retain the query. The app retains
ownership of the selected entry, the display choices it persists as one
`hotsheet.ux-demo.display` record (`src/ux-demo/display-preferences.ts`), and whether Kerf's
Catalog settings pane (KF-0AY6AE) is collapsed. The pane starts collapsed and collapses again on
every selection; below Kerf's narrow breakpoint it is a transient overlay that also collapses on
resize, Escape, or an outside press.

The demo is registry-driven (HS2-HMVBZW). Every `src/ux-demo/*-demo.tsx` file exports a
`demoModule` naming the catalog entries it renders (`Demo`, optional `Settings`, and `reset`)
and an optional `wire(root)` that installs that file's delegated, window, and document
listeners in one disposable scope. `src/ux-demo/registry.ts` maps catalog ids to entries and
wires the modules in their original listener-registration order. The selected entry's `Settings`
form is passed to the Catalog's `settings` pane, so only entries with settings get the pane and its
Show/Hide settings toggle (`data-action="toggle-settings"`).
`main.tsx` keeps only the catalog chrome: mounting, Kerf `wireCatalog`, the staged context-menu
and top-layer helpers, Reset, and the shared ticket and project-tab menu dismissal.
Shared fixtures live in `src/ux-demo/fixtures.ts`. Stateful Web Awesome control properties stay synchronized when a demo
reset restores its canonical mock state. Every settings form ends with a Reset action, including the
TicketInspector, AIConversation, QuickTicketComposer, and ContentTransition forms (HS2-X1SM48).
The catalog Action Log and the remaining review tooling are described below.

Kerf beta.83 removes the Catalog geometry overlay API. The UX demo no longer outlines
transparent component bounds or external margins.
The beta.83 Catalog keeps its checkerboard preview stage and responsive controls. Long desktop
sidebars reveal both the initial deep link and later controlled selection without moving keyboard
focus; compact layouts retain Kerf's default no-forced-scroll guard.

Hot Sheet publishes its package-qualified consumer metadata in
`clients/web/ai/component-catalog-extension.json`. Its entries record every app-owned
component or composition's purpose, appropriate and inappropriate uses, public CSS/token
hooks, documentation, and explicit margin/border/padding owner. Since Kerf beta.94
(KF-K1SY5X, HS2-HMVBZW) the selection catalog is generated from the author metadata in
`clients/web/kerf.components.json` (`package.json#kerfComponentCatalog`):
`npm run catalog:generate` runs `kerf-component-catalog --write` and `npm run catalog:check`
prevents drift. The generator also writes `ai/component-composition.generated.json`, which the
doctor profile reads directly: `kerf.components.json` declares `wiring.sources` helper locations
and JSX-prop zones (create-kerf-component beta.98), so the hand-kept composition extension is gone
(HS2-BHQWK6). AI and human consumers
must search this extension before the installed Kerf component catalog, retain the source
package identity, and use the ownership fields to avoid duplicate wrappers or insets.

Composition entries carry a Composition Catalog tag, as in Kerf UI's catalog (HS2-AEHES7); the per-entry last-modified stamps and their
development feed were removed (HS2-HMVBZW).
The demo loads the same shared global sheets as the app entry (`cursor-semantics.css` and
`hot-sheet-tokens.css`, which carries the coarse-pointer textarea tokens), so touch textarea
auto-grow is representable in the catalog without duplicating component CSS (HS2-YBBJEN).
The catalog lists only built components; unbuilt placeholder entries are not cataloged (HS2-EGHCRQ).

The catalog ships a grouped, searchable component index, isolated examples and composed
screen scenarios, and persistent light/dark and reduced-motion controls. A `?component=`
link selects the catalog entry and restores it on reload. `ux-demo.spec.ts` covers filtering,
focus after clearing the filter, theme switching and entry reload. The display preferences
unit test covers persistence.

Individual demos declare specimen dimensions through `CatalogExample` and report mock
actions through `DemoEvent` where useful. Stats This Mac accepts a scenario in its entry link,
such as `/ux-demo?component=stats-this-mac&scenario=failed` (HS2-XF6W6M). Opening or
reloading that link seeds the existing Scenario control and specimen. Unknown, missing,
or ambiguous selections use All Normal. Changing Scenario or choosing Reset updates
the current specimen without writing browser history. Reloading reapplies the linked value.

The catalog keeps a visible Action Log for the selected entry (HS2-89692E,
`src/ux-demo/action-log.ts`). It records every `data-action` a reviewer clicks inside the
entry's examples and every change of a `DemoEvent` report, newest first and numbered, up to 50
lines. A repeated action keeps its own line even when its report text does not change. A
report's first rendered text and blank reports are not logged, and settings edits are not mock
actions. The log renders as a trailing `CatalogExample` labelled Action Log only after something
was logged, so untouched entries keep their geometry. Its entries sit in a Kerf `Disclosure`
titled Entries with the count as its detail. The disclosure starts closed and renders no entry
text while closed, so a report's text is never duplicated on the page until a reviewer opens it
(HS2-ADB6HX). Once opened it stays open across entries until it is closed or the page reloads.
Reset, selecting another entry, and reloading clear the entries. The log is not a live region,
because each `DemoEvent` already announces.

Remaining review tooling is tracked separately: viewport presets for desktop web, Tauri/macOS
and narrow inspector states wait on a Kerf Catalog preset API (KF-8J8TAK, HS2-B00MGN);
scenario links for every entry (HS2-91HYN6); keyboard and focus demonstrations (HS2-4275KJ);
and the mock service layer below (HS2-775N1M).

The mock layer should implement the same client-facing service interfaces as the real
HTTP/WebSocket adapters:

- seeded projects, provider connections, tickets, notes, attachments, terminals,
  commands, activity, notifications, permissions, and repository status
- configurable latency and failures
- live event playback and reconnect behavior
- provider capability variants
- optimistic success, server rejection, conflict, and stale-data scenarios
- a reset action that returns every demo, rendered output, and live inspector control
  property to a deterministic baseline without closing the inspector; a subsequent
  edit must still propagate normally

Every stateful demo's browser contract walks the complete round trip: assert its initial
controls and output, change every exposed setting, reset or replace state, assert every
live control property and output, then edit once more. Tests exercise every visible
action. For Web Awesome elements, `value`, `checked`, focus, and relevant emitted events
are authoritative test surfaces; matching attributes alone do not prove UI state.

Initial composed demos:

1. Full list-mode shell matching the supplied wireframe.
2. Ticket inspector editing, reader escalation, notes, and attachments.
3. Ticket list states and keyboard/multi-selection behavior.
4. AI busy state and permission request flow.
5. Bottom terminal drawer with two sessions and viewport-size mismatch.
6. Multi-project tabs with local, remote, reconnecting, and attention states.
7. Empty, loading, error, offline, and unsupported-provider states.

## 11. Interaction decisions and Kerf adoption

[Web client and Tauri requirements](06-clients.md#63-web-client-and-tauri-desktop-host)
own the settled behavior for rail and drawer collapse and size restoration, list
selection and inspector presentation, project tab identity, and responsive action
placement. The terminal drawer composition is in §6.

### Kerf beta.107 corrections

Beta.107 keeps the compact workspace sort `Select` under its group's single focus ring
(`KF-GWSEWC`, HS2-W62C47). Its context-mode `PopupMenu` honors `placement="top-start"`,
so the Drive options popup opens above the control at desktop and phone widths
(`KF-MXM1SH`, HS2-S97ETV). The restored browser checks cover both behaviors.

### Kerf beta.106 adoption

Beta.106 (HS2-BH7NZ4) removed Hot Sheet's remaining dependence on Web Awesome inside Kerf components:

- **Renames.** `AppTab` is `TabBarItem`, `TokenSearchField` is `SearchField` (with `kui-search-field*`
  classes and `data-search-field-*` attributes), and `Composer` is `MessageComposer`, whose action
  row is a Kerf `Toolbar` taking the Send button as `trailing`. `IconButton`/`IconToggleButton` are
  one `Button`; the attachment rows' icon-only actions are compact plain Kerf `Button`s.
- **`DialogSurface` is the native `<dialog>`.** Every Kerf dialog passes its title as `label`, its
  buttons as `footer`, and its identity (`data-key`, `data-dialog-component`, `data-controlled-open`)
  as `rootAttributes`; the surface's own `data-component` is protected, so app targets use
  `data-dialog-component`. `controlled-open.ts` opens and closes them with `openDialog`/`closeDialog`,
  and close handlers listen for `kui-request-close` (or `close` after the exit motion). The dialog
  takes initial focus on its panel unless an element has `autofocus`. The quick ticket composer is
  one of them (HS2-CR912H): an accepted close request clears its open state at once and keeps the
  draft on screen through the exit motion, and its native `close` then resets the draft unless it
  reopened. Its source label and Cancel and Create ticket actions are the docked `footer`, with
  Create ticket joined to the body form by its `form` attribute, and `maxHeight="viewport"` bounds
  it by the dynamic viewport, so the actions stay in view on a 390x900 phone (HS2-QNKA3Z). Raw Web Awesome dialogs (ticket reader, Not Working, ticket source setup, terminal
  rename, HS1 migration) are unchanged.
- **`PopupMenu` and `Select` are Kerf popovers.** Code reads a menu's state from its opener
  (Kerf's exported `isPopupMenuOpen`, HS2-HJNN9T), opens one with `openPopupMenu`, and follows its close through the
  panel `toggle` event; a Select is a `kui-select` whose `value` and bubbling `change` are unchanged.
  The Web Awesome keyboard and reopen workarounds (`wireWorkspaceOverflowKeyboard`,
  `allowInterruptedDrawerPopupShow`) are gone, since Kerf's menus own keyboard opening and focus.
- **Alignment.** `List vAlign="middle"` gathers several children (`KF-3ZJ9PF`), so the terminal
  dashboard feedback copy is one `List`.
- **Doctor.** Select labels follow title case (`KUI-D040`); `ChoiceChips` is wired at both entries
  and the attachment intent picker keeps independent checkboxes with `multiple: 'toggle'`. Kerf now
  discourages `wa-button`, `wa-input`, `wa-textarea`, `wa-checkbox`, and `wa-progress-ring`.
  Standalone actions use Kerf `Button`, including dialog footers and icon-only actions. Their
  delegated action is the `action` prop; application metadata is passed through `rootAttributes`.
  `QuickTicketLauncher` and `TicketViewAction` use Kerf `Button` in TabBar's `end` zone since
  beta.109 accepted it (`KF-535H1M`, HS2-H2ASWT), removing the two exact `KUI-L301`
  exceptions. HS2-SKD293 adopted Kerf `Checkbox` for boolean settings, provider defaults, and
  demo controls; HS2-3GJZGG and HS2-1MSTXP then moved every settings toggle that saves the moment
  it changes to Kerf `Switch` (Features, App and Project General, Terminals), keeping `Checkbox`
  for options a form submits or a separate Apply installs, and `ProgressRing` for the live-claim ETA. HS2-CQ1TZN adopted Kerf
  `TextField` for the remaining Web Awesome single-line and multiline fields. The native
  ticket draft editors and date/time helper retain their separate contracts.
  The `KUI-L203` exception for Kerf's stale `MessageComposer` composition zone (KF-Z00DKT) was
  removed in the beta.123 upgrade once the doctor no longer reported it (HS2-T8SPNP).

### Kerf beta.24 layout adoption

Settings and notification navigation, command rows, connected provider rows,
ticket-note cards, and terminal operations summaries use the package `List` for
vertical layout and explicit gaps. Their existing navigation landmarks, actions, and
pane/workspace scroll owners remain unchanged. `List` adds no list semantics;
semantic `ul`/`li` collections and ticket listboxes retain their existing structure.
The terminal rail lists tickets on its NavStack view's Pane, on the sidebar's normal surface
(HS2-ZJX00P) with its list groups inset 8px (HS2-YPYDV7), and divider-free
toolbars use `dividerSides=""`. These compositions are exercised in their existing UX
demos and production flows.

The dedicated **List** demo exposes compact, standard-gap, and custom-gap scrollable
examples using the package component unchanged, including explicit edge dividers.

### Kerf beta.59 adoption

HS2-MYVVK3 moves `clients/web` and `spikes/kerf-webawesome` to Kerf 5.0.0-beta.59 (`kerfjs`,
`@kerfjs/ui`, `eslint-plugin-kerfjs`). Beta.59 fixes the duplicated `KUI-L201` report for a
`rendersAs` wrapper (`KF-KV08Y0`), so `TicketSearchField` and `WorkspaceControls` now declare
their Toolbar parent directly in `clients/web/kerf.components.json`
(HS2-N0R5W0). Beta.59's composition catalog omitted the FloatingToolbar → ToolbarControlGroup
edge. The version-pinned adapter then used by the client covered beta.58 and beta.59
(HS2-10KEHN). The current lint entry runs the doctor through
`clients/web/scripts/lint-web-observations.mjs`. Beta.59 also added an
opt-in managed `SearchFieldModel` (grammar, suggestions, evaluation) for `SearchField`
and extends `PopupMenu` for nested and context actions; Hot Sheet kept its app-owned
`TicketSearchField` suggestions until beta.62 closed the model's API gaps (the
`SearchFieldModel` evaluation below, `HS2-HHRYP9` and `HS2-06Q4MG`; adoption in `HS2-5JXBQY`). HS2-CSRJ9Y moved every button-triggered command menu onto
`PopupMenu`: the workspace overflow menu (`WorkspaceOverflowControls`, `data-workspace-overflow`
root, items carrying `data-workspace-overflow-kind`/`-action`/`-state`), the command editor's
per-row Edit/Delete menu and its AI configuration menu, and the in-conversation model menu
(`data-conversation-model-menu`). The shared Provider/Model/Effort submenus now exist in two
forms from one module: `providerModelEffortEntries` (typed `PopupMenuEntry[]`, checked choices,
`data-value` attributes for the existing click handlers) for those menus, and the JSX
`ProviderModelEffortSubmenus` still used by the pointer-positioned menus. HS2-2EHD8R then moved
those pointer-positioned menus (drive options, ticket row, attachment, app tab, saved view,
terminal tile) onto `PopupMenu` context mode and retired the JSX submenus, so every command menu
is a `PopupMenu`. Each menu still renders from its app signal (the signal owns dismissal, and the
menu exists only while it is set). HS2-H4JZDQ retired the app-owned `ContextMenuAnchor` wrapper:
each menu now renders Kerf's `anchor={{ x, y }}` (KF-FXGW0C) and carries its identity on
`rootAttributes` (`data-context-menu="<surface>"` plus target ids), which capture-phase dismissal
and tests select. One `effect` per signal (`revealContextPopupMenu` in
`clients/web/src/context-menu-position.ts`) calls Kerf's `openPopupMenu` once the morph has placed
the element, retrying through a microtask and a frame, and a mutation observer reopens a replaced
host or restores an inline anchor a morph stripped. Kerf does not yet name the open menu panel from
`label` (KF-AB4ZVD), so the menus are temporarily unnamed to assistive technology. The Drive menu re-reveals after each provider/model/effort choice because
Web Awesome closes a menu on selection while the app keeps it open; its anchor is the drive row's
top-left corner (`placement="top-start"`). A command-editor row's right-click opens that row's
PopupMenu in place. Raw `wa-select` pickers moved to `Select` in `HS2-CWA0S6`. HS2-W0N1KP then
converted the UX demo stages' hand-written pickers (the catalog inspectors' scenario, presentation,
status, appearance, variant, size, priority, and category selects, plus the ToolbarControlGroup
demo's popup menu) to `Select` and `PopupMenu`; the demo keeps staged context menus open through
the same helper and mirrors Web Awesome's `wa-hide` into its demo menu state in a later task, since
its bubble-phase Escape handlers run after Web Awesome consumes the key and a selection's item click
must finish dispatching before the menu state clears.
`PopupMenu` submenus cannot hold a divider (`KF-7KR1BC`), so the Model submenu's separator
before "Other…" is absent in the entries form. HS2-CWA0S6 then replaced the raw `wa-select`
value pickers that Kerf `Select` covers: the Permissions settings' automatic-decision and delay
selects (`settings-workspace.tsx`) and the ticket-source setup dialog's preview-state picker
(`ticket-source-setup-dialog.tsx`, demo only). The terminal visibility dialog's "Item types"
picker kept raw `wa-select`/`wa-option` markup until `KF-F68TJS` shipped disabled choices and
bulk actions in beta.62; HS2-8ZC1YB then moved it onto a controlled multiple `Select` with
`disabledReason`, `selectAllLabel`, and `clearLabel`, deleting the app's morph-skip island and
its MutationObserver value sync. `KUI-L301` (discouraged Web Awesome elements) fell from 108 to
102 with the PopupMenu adoption, to 94 with the Select adoption, to 76 with the context-menu
adoption, to 9 with the demo-stage conversion (HS2-W0N1KP), to 2 with the picker adoption, and
to 0 when HS2-84751P rendered the visibility dialog's group context menu as a context-mode
`PopupMenu` (revealed through the shared `revealContextPopupMenu` helper at the pointer, with the
Rename… and danger-toned Delete items). It is a warning-level rule without an exact budget,
so the remaining count is tracked here rather than in the doctor script. The related warning-level
`KUI-L401` (a module rendering `Select` or `PopupMenu` should import its `register` entry) stays
accepted: the app registers those elements once in its entry points, because the register modules
touch `document` at import time and would break the node-side component unit tests. Beta.59 also sizes a compact PopupMenu trigger from its ToolbarControlGroup's `size="compact"` prop, so the terminal drawer's create menu uses that prop instead of an app `::part(base)` rule; the last budgeted `KUI-L011` finding is gone (`KUI-L011` 1→0) and every other budget is unchanged.

### Kerf beta.57–58 adoption

Beta.57 fixes delegated action matching when an earlier handler synchronously rerenders
and recycles the event target. Beta.58 adds `Toolbar` leading/center/trailing composition
and `ToolbarControlGroup.relocateOnCollapse`; these are available to future panel work
without changing Hot Sheet's existing toolbar layouts. The UI doctor now diagnoses
previously unreported component anatomy and styling ownership. Hot Sheet pins the first
beta.58 report by diagnostic ID, then reduces that baseline in HS2-GTX61Q
(HS2-SM3JK0). The Claude Code kerf-app drop-ins were updated to 1.25.0.

### Kerf beta.56 adoption

Beta.52–56 (HS2-QCSPDH) changed several things Hot Sheet depends on:

- **Custom elements own their `role` and `aria-*` (KF-KQWZ8M).** A re-render no longer removes a
  custom element's host `role` or `aria-*` just because the template omits it. A conditional
  attribute on a Web Awesome host (`wa-dialog`, `wa-dropdown-item`) therefore always renders an
  explicit value — `aria-hidden="false"`, `aria-modal="false"`, `aria-current="false"`, or an empty
  `aria-describedby` — rather than relying on the morph to remove it; otherwise a dialog opened after
  being hidden kept `aria-hidden="true"` and dropped out of the accessibility tree.
- **Catalog on Workbench.** The UX catalog is a Workbench of Panes, Toolbars, and Lists: the demo
  imports those primitives' CSS, gives its root a definite height (`.kui-app-root`), and passes its
  collapsed signal to `wireCatalog`, so the sidebar becomes a transient overlay on a small screen.
- **Toolbar control band (KF-KM1E5V).** Toolbar zones top-align against one control band; an
  app-owned control in a zone (the inspector's slug button) sizes itself to
  `--kui-toolbar-group-size` to stay centered in it.
- **Icon tile (KF-XZD841).** A direct icon in a `ToolbarControlGroup` is a 16px glyph centered in the
  control slot; heading glyphs use it instead of an app-owned 22px size.
- **Floating toolbar inset.** Kerf reads `--kui-floating-toolbar-inset` as an optional override, so
  app `calc()`s spell out its default; a ResizableRegion restore corner owns the inset for a restore
  toolbar composed there.
- **`TabBarItem` owns `data-pending`.** Project tabs publish their opening state as the app-owned
  `data-project-pending`.
- **Visual tokens.** Light-mode brand and danger fills darkened for WCAG AA contrast, and
  Web Awesome reflected defaults (for example a divider's `role="separator"`) render in Select
  options.

Beta.55 also shipped a restore-corner `:has()` rule that made style recalculation about 7× slower;
Hot Sheet stayed on beta.51 until beta.56 fixed it (KF-MEV7Q1).

### Kerf beta.51 adoption

Beta.51 (HS2-KMDJRH) changed four things Hot Sheet depends on:

- **Custom-element `open` is user-agent-owned (KF-900A8V).** A re-render no longer removes a live
  `open`, so controlled dialogs mark themselves with `data-controlled-open` and
  `src/controlled-open.ts` drives the live state after each render. Uncontrolled popups keep the
  new protection.
- **`SelectChoice.color` accepts only foreground colors (KF-CW8DVX).** Category and priority
  choices use `foregroundColorVar` over app-owned tokens; urgent and low priority gained
  `--hs-priority-urgent` / `--hs-priority-low` aliases that keep their Web Awesome loud hues.
- **Icon-only Select centering and caret (KF-Y3YZBE, KF-VAV2JT).** Kerf now centers the trigger in a
  single-control group, so the app's centering workaround was removed; the whole single-control
  pill is the hover surface.
- **ListHeader markup and action axis.** Labels carry `data-border`, counts render as a quiet
  `Badge`, and a header action is centered on the shared trailing toolbar-action axis (KF-NRB76K),
  so the sidebar's Add view action lines up under the sidebar toolbar control.
- **Explicit grouped search.** The token-search groups now declare `content="search"` and
  `focusRing="halo"`, and their `SearchField` uses `presentation="toolbar-group"`; beta.51
  replaced the implicit `:has()` detection, without which the field drew a second border and lost
  its focus halo.
- **Pane edges are safe-area aware (KF-CZ3CBS).** The pane owns its header/content/footer inline
  padding, so the project sidebar's footer inset moved to an inner `.project-sidebar__footer-content`
  box instead of padding the pane footer itself.
- **Catalog.** `CatalogExampleStack` now caps examples at a 736px measure; Hot Sheet's catalog lifts
  it for its application-width compositions, and the catalog sidebar scrolls its pane content.

The toolbar row now top-aligns while the search field is expanded, so the peer controls stay at
exactly the same position as the field wraps (the HS2-W843B4 requirement, previously met only
within 4px).

### Kerf beta.49 configuration-first adoption

Beta.49 adds first-class `Text`, `Grid`, and `Spacer` components, baseline-aware
`Row`, side-selectable text/control insets, and `ListHeader.inline`. Hot Sheet treats
those as component configuration rather than invitations to reproduce their geometry
in product CSS. The initial adoption removes the terminal rename stylesheet, replaces
Code Review's custom equal-column grid and heading wrapper with `Grid` and canonical
`ToolbarText`, projects nested command-heading density through `ListHeader`, and uses
the inline header presentation for terminal-operation summaries. The note empty state
also moves from the deprecated `horizontalOnly` alias to `sides="rl"`.

Responsive column-count changes, asymmetric tracks, ticket-state visuals, and other
domain semantics remain application-owned. Remaining legacy shadow-part, private-token,
and hand-written layout migrations are tracked separately so each can retain behavioral
and visual coverage rather than becoming an unreviewed package-upgrade rewrite
(HS2-737H3X; follow-ups HS2-06GDW3, HS2-S3BXC0, HS2-HD1SCC).

Hot Sheet does not reach through Kerf's private descendant classes or assign its
uncataloged tokens. Product-specific list metadata uses application-owned classes,
command colors use application-owned root declarations, and toolbar selection uses
`ToolbarControlGroup`'s public `selectedChrome` and `selectedTone` configuration.
Each bounded master/detail surface declares its navigation and detail scroll owners
directly. Exact analyzer exceptions are reserved for documented Web Awesome shadow
parts, which remain an intentional external-component boundary rather than a Kerf
extension point (HS2-06GDW3).

The beta.49 forced-geometry review was also checked case by case. Supported recurring
geometry now comes from component configuration: terminal tabs use `size`,
`presentation`, and `nameOverflow="visible"` (no label cap since HS2-MDJCV9; it replaced
`labelMaxWidth`); inspector tabs use `presentation` and
`allocation`; the workspace sort uses `selectedPresentation`; comparison controls use
the compact toolbar-control size; and the project strip uses adjacent trailing-action
placement. Spinner and empty-state sizing is attached to product-owned classes rather
than Kerf descendants. The remaining analyzer review findings are intentional
application layout: responsive shell/toolbar placement, bounded master-detail panes,
domain-specific source rows, and container-dependent truncation. Kerf beta.49 has no
prop that expresses those host-layout constraints, so they remain visible as review
findings instead of being hidden by profile exceptions.

The follow-on layout pass moves the shared vertical rhythm and action alignment in the
manual-model, saved-view, bulk-ticket, project, trash, keyboard, and provider-setup
surfaces to Kerf `List`, `Row`, `Text`, `Grid`, and `Spacer` primitives. Forms and dialog
hosts keep their native semantics, keyboard shortcut collections remain semantic
`ul`/`li` lists, and Web Awesome footer slots remain on their required host elements.
Application CSS still owns responsive column collapse, project path input/action tracks,
and shortcut-row geometry because those policies are asymmetric or container-dependent
rather than reusable Kerf component configuration (HS2-S3BXC0).

### Kerf UI doctor baseline

**Policy (HS2-AD9WRF, maintainer, 2026-09-30).** Styling a Kerf UI component with application
CSS is a bug. Kerf components are configured through their props, variants, and public
`--kui-*` tokens; application stylesheets never take a `.kui-*` class, a Kerf-rendered part,
or an app class placed on a Kerf root as their subject. When Kerf lacks the prop, token, or
component the app needs, the fix belongs in Kerf (a `KF-*` ticket, adopted when it ships),
not in an override. Application-owned components keep CSS for their own markup, including
native HTML and raw Web Awesome elements, and surfaces compose Kerf components before
implementing custom ones. The `KUI-L019` and `KUI-L022` budgets below are the tracked
residual of that policy and only ever decrease. A direct maintainer request for a visual
change does not override the policy (HS2-JS9PSP): when meeting it would restyle a Kerf
component, the agent asks for feedback or proactively files the `KF-*` request instead of
writing the override.

The residual is gated on Kerf releases rather than on app work: every Kerf API request
from HS2-G5K1V0 (`KF-XNRXCK` Toolbar zone layout, `KF-9K8PTV` Select trigger width and
selected typography, `KF-8SD2EP` ListItem/ListHeader geometry and per-part color,
`KF-E47GAW` TabBarItem/TabBar names and strip geometry, `KF-96T4HM` StateBanner layout,
`KF-FT9R9M` ResizableRegion/FloatingToolbar placement, `KF-GC3RKN` SearchField, Text,
ValueTable, ToolbarText, and app-root tokens) is completed in the Kerf store and awaits the
next `@kerfjs/ui` release after 5.0.0-beta.59, when `HS2-PKPGGZ` replaces the corresponding
rules. The remaining `wa-*` subjects wait on `KF-PDPAVF` (tag chip), except the cursor policy
rules, which are deliberate (the drive-options submenu rules went with HS2-2EHD8R). `KUI-L022` is
at zero: HS2-3J2PX3 retired the visibility Toolbar's class by moving its configuration onto its app
wrapper through Kerf beta.62's `--kui-toolbar-inset` token (`KF-3EZ92R`), HS2-WF3W6A retired the
drawer grid tab's class with Kerf's `pinned` TabBarItem (`KF-DTFQSC`; the control moved to the
TabBar leading zone when beta.123 removed `pinned`, HS2-T8SPNP), and HS2-T67Z3N retired the project
tab's class with Kerf's `dropTarget` and `nameOverflow` props (`KF-373HYM`): the drag handler marks
`data-drop-target` on a tab it hovers, and the strip sets the attention, drop-target, and
disconnected colors through the public `--kui-tab-bar-item-*` tokens.

The web package checks in a workspace-scoped `.kerf-ui-profile.json` and
`.kerf-ui-doctor.json`. The profile's exact file-and-rule `exceptions` are a shrinking
budget (HS2-AF1Q16): an analyzer run without them showed only 17 of the former 48 still
suppressed a finding, so the 31 stale entries were removed. Kerf beta.139 shipped `KF-A9H745` (independent inset surfaces) and
`KF-R55A9X` (literal-union class modifiers), which retired 13 more entries (HS2-23GC8C).
HS2-5FFT4J retired the `TicketInspectorPanel` `KUI-L008` entry. Its root class is now one
finite template, and the forwarded panel class is a literal union. `SidebarPane` types its
forwarded class as a literal union too. Kerf beta.140 classifies that bare typed
`className={className}` forward (`KF-7MBEBY`) and starts a new inset chain at an absolutely
positioned child (`KF-F24ZM8`), so the `SidebarPane` `KUI-L008` entry and the chat preview card's
`KUI-L004` entry suppressed nothing and were removed (HS2-KPZY3Y). The last, a `KUI-L011` entry
for the quick ticket composer's raw `wa-dialog` parts, went when HS2-CR912H moved the composer onto
Kerf `DialogSurface`, so the profile holds no exceptions. HS2-9HDSJB moved the last four raw
`wa-dialog`s (terminal rename, HS1 import, Not Working, ticket source setup) onto `DialogSurface`
the same way: a keyed wrapper, `data-dialog-component` (or the dialog's own data attribute) as its
identity, `data-controlled-open`, and a `kui-request-close` handler that clears the app state in the
same turn. The HS1 import and a Not Working submission refuse a close request while busy, so the
panel pulses. A policy case in `src/kerf-ui-profile.test.ts` fails on any new raw `wa-dialog`.
`src/kerf-ui-profile.test.ts`
pins the exact ids. It requires every target to exist and still contain the flagged
construct (`::part(`, the named classes, the quoted expressions), and requires every
rationale to name an owner from its checked-in open-Kerf or adoption list, so an archived
slug such as `KF-E2J9ND` fails. Since beta.139 the doctor itself fails on an exception that
suppresses nothing (`KUI-P032`, `KF-NFVFDG`).
The doctor runs catalog,
TypeScript, isolated Kerf ESLint, and analyzer stages in full mode with a content cache.
Browser evaluation remains disabled unless a developer explicitly supplies a trusted
URL, for example `npm run ui:doctor -- --browser-url http://127.0.0.1:4173`.

`npm run ui:doctor` is the repeatable local and CI gate: since HS2-Z44YPD (Kerf 5.0.0-beta.69) it is
the doctor's `--full` command (run through `node --max-old-space-size=4096` since HS2-TY5JHN, so its
type-aware stages do not hit Node's RAM-derived default heap on small CI runners), with `"failOn": "warning"` in `.kerf-ui-doctor.json`, so any
active error, review finding, or warning fails it (`KF-6S5EKX`). The interim wrapper script from
HS2-6PD4FS is gone. Known, tracked gaps are not budgeted; they are documented `suppressions` in
`.kerf-ui-doctor.json`, each with a rationale naming the Kerf ticket whose adoption removes it.
HS2-DAMHD1 adopted Kerf's toolbar yield, fill, placement, tiny-visibility, and Select title
APIs, and HS2-AEK8GK removed the `KUI-L022` grow-floor hook on `TicketSearchField` by adopting
`sizing="grow"` once Kerf 5.0.0-beta.70 kept its basis floor (`KF-K4VBTS`). Beta.76's stricter
`KUI-L022` analysis identified eight remaining component files that need Kerf APIs for heading
icon-tile tone, workspace-header width visibility, grouped-search anchors, or gallery filename
tone. HS2-6HPE7R pins `kerfjs`, `@kerfjs/ui`, and `eslint-plugin-kerfjs` in the web client,
plus `kerfjs` and the ESLint plugin in the compatibility spike, to the published 5.0.0-beta.80
following the beta.77 upgrade in HS2-X0FS92. HS2-Z7Q3PY advances the same five exact
package pins to 5.0.0-beta.81.
HS2-458BS5 advances the five exact pins to 5.0.0-beta.82. Beta.82 also derives
Web Awesome button, input, and select corner radii from Kerf's
`--kui-layout-rounded-radius` token (12px by default); pill and circular controls
retain their own radius. The terminal ticket rail supplies per-view
`toolbar.leading`, `toolbar.center`, and `toolbar.trailing` through the structured
NavStack toolbar, and its sunken scroll surface through `pane.appearance`. The repository
popover supplies compact SplitView actions through `compactStack.*.toolbar.trailing`.
HS2-ARMAX3 advances all five exact pins to 5.0.0-beta.83. This release changes Kerf's
Catalog stage and background controls, adds a TabNavigator sunken separator option and
an anchored UI surface, and keeps narrow Catalog controls visible; Hot Sheet verifies its
existing Catalog and workspace flows against the new packages.
HS2-6999AW advances the same web-client and compatibility-spike pins to 5.0.0-beta.84.
The release includes toolbar visibility and measurement fixes plus stricter UI Doctor
composition checks; Hot Sheet validates its existing toolbar, Catalog, and workspace
flows against the updated packages.
HS2-BMSHSC advances the same five exact pins to 5.0.0-beta.85. This release exposes the
documented Pane `--kui-pane-scrollbar-gutter` token in Kerf's public component catalog,
generated guidance, and composition metadata, so doctor and ESLint accept it. Hot Sheet
does not currently set this token; its existing Pane, toolbar, and Catalog flows remain
covered by the upgrade gates.
HS2-WATFM5 advances the web client and compatibility spike to 5.0.0-beta.87. This release
rounds inspector TabBar strips and tabs, fixes the Catalog filter placeholder after
rerenders, and clarifies translucent sunken theme guidance. Hot Sheet matches its
icon-only inspector tabs to the inset rounded track and verifies inspector tabs and
Catalog filtering against the updated packages.
HS2-309T7K advances the web client and compatibility spike to 5.0.0-beta.88. This release adds controlled
Contrast, Reduce motion, and Background settings to Kerf's Catalog and updates its UI
composition guidance. Hot Sheet's existing toolbar and search contracts continue to use
the same component API.
HS2-H2RZGB advances those aligned pins to 5.0.0-beta.90. Beta.89 improves Catalog
preview sizing and recognizes registration imports reachable from the app entry. Beta.90
clarifies event-driven server-backed updates, timer cleanup, and enabled-action cursor,
keyboard, focus, and disabled cues. Hot Sheet keeps its existing component APIs and
checks the upgrade with Kerf UI doctor and browser flows. Beta.90 still pushes a
twelve-tab drawer strip 115px past its rail when `snapTabs` is enabled, so Hot Sheet
kept that option disabled until Kerf beta.99 (KF-3Q98FJ) kept the snap end room inside
the strip; HS2-3P7TZV re-enabled `snapTabs` on the terminal drawer TabBar. HS2-6CY096 later
turned `snapTabs` off on both the drawer and project strips at the maintainer's request.

Beta.80's component-style doctor checks recognize explicit classes matching five application
component roots: AppLoadingIndicator, SettingsWorkspace, TicketRowContextMenu,
TicketSourceSetupDialog, and TicketSourcesSettings (HS2-8ZM85Z). Their existing selectors
remain for compatibility, and the named classes live in each component's own stylesheet.
Beta.81 recognizes `ToolbarControlGroup` in Kerf's documented TabBar zones, retiring the two
`KF-KJYK46` suppressions. The app composition catalog now describes `MainShell.headerActions`
and `TerminalTicketRail.controls` as Toolbar content slots, and `WorkspaceControls` as the
fragment of groups it renders rather than a single group root (HS2-PC9DVB). The strict doctor
gate retains one `KUI-L201` suppression for the UX demo's `Catalog.headerActions`: Kerf's
Catalog forwards that prop to a Toolbar trailing zone but has no composition entry for the
analyzer to recognize. `HS2-PC9DVB` remains open for that upstream contract and suppression.
Kerf beta.77's `ToolbarControlGroup.tileTone` (HS2-RXXXPH, KF-VH4B52) now paints direct
decorative heading icons in brand, success, or danger quiet tones. The command editor retains its
app-owned custom-color icon span centered inside a borderless Kerf group; the generic heading root styling
and all five heading suppressions are gone. Kerf `expandedOverflow="visible"` also replaces the
grouped-search root overflow override (HS2-PV2AG1, KF-M8SV15). The gallery filename now uses
`ToolbarText tone="dark"` (HS2-V5VS0A, KF-7288MD), removing its cross-component color rule.
The workspace header now expresses its 176px, 224px, 416px, and 480px thresholds through
Kerf `hideBelow`/`showBelow` props (HS2-BBG8ZC, KF-MXE9YV). Hot Sheet's five fixed
pixel thresholds are wired by `wireWorkspaceToolbarVisibility`, which watches only the
workspace toolbar's width and relevant markup. It preserves Kerf's visibility marker and
avoids the document-wide CSS probe that remeasured every control during terminal output
and ordinary typing (HS2-TC93GZ).
The open search slot also watches its inline style so measured width is restored after a
reactive rerender. It defers that repair to the next animation frame and compares widths
within CSSOM pixel precision; repeated fractional writes otherwise stall search
interactions (HS2-J9NJN3).
The rail keeps its wrapping controls and omits its formerly hidden overflow menu. The
`KF-MXE9YV` suppression is removed; `src/kerf-ui-profile.test.ts` pins the remaining app
wrapper exceptions so they can change only deliberately.

Kerf 5.0.0-beta.70 (HS2-1GPHS5) added `KUI-L023`, the markup-borrowing rule. It flags a module that
renders markup owned by another component. On beta.70 it also read HTML string literals in unit-test
assertions as markup the test rendered, so 14 test files carried temporary per-file suppressions
citing `KF-GESM24`. Beta.72 skips `*.test.*`, `*.spec.*`, and `__tests__/` modules for
`KUI-L023`, so HS2-DF9N3D removed every suppression (`HS2-51MB3F`); the doctor's stale-suppression
check (`KUI-D001`) would now reject them. Beta.69 credits wiring calls
reachable from a declared entry and resolves app-owned helpers through the composition catalog's
`wiring.sources`, so the former `KUI-L401` suppressions are gone (`KF-KWMJMS`, `KF-XKMC7W`,
HS2-Y2QG3G). The doctor report keeps counting suppressions as `suppressed`. The Kerf ESLint rules the
gate cleared (`kerfjs/require-delegate-disposer`, `kerfjs/prefer-attr-selector`) are also enforced
by `npm run lint` with `--max-warnings 0`. Earlier releases carried an exact per-id error/review
budget that only ever decreased; HS2-9ME409 and HS2-TF76Z2 drove it to zero.

#### Component CSS ownership guard (HS2-EWYDH7)

Since Kerf 5.0.0-beta.69 (`KF-5X1TWD`) the doctor runs with `"ownership": "component"` in
`.kerf-ui-doctor.json` (HS2-HGAH8E). In that mode a catalog entry owns only the stylesheets in its
`styleSources` and its `source` module, so the doctor's ownership rules (`KUI-L019`–`KUI-L023`)
also apply between Hot Sheet's own cataloged components. The three composition entries in
`kerf.components.json` declare their `styleSources`. Since HS2-1GWX47 the config
also sets `"ownershipContext": "any"` (`KF-WMMDDW`), so a cataloged sibling's class used as selector
context or inside `:has()` fails the doctor too.

Since Kerf 5.0.0-beta.72 (HS2-R9GQJE) the doctor runs strict:

- `kerf-component-catalog` emits `source` on every selection entry, and
  `src/ux-demo/catalog.test.ts` requires it to name an existing module.
- `"implicitComponentOwnership": true` judges uncataloged modules that import CSS, such as
  `LoadingSpinner`'s `active-claim.tsx`.
- `"ownershipGroups"` declares the shell stylesheets (`src/style.css` and
  `src/ux-demo/style.css`) with the modules they serve.
- `"ownershipContext": "any-package"` also reports Kerf classes used as selector context.

Two app findings were real. The since-removed dev-review dialog restyled the shared `.app-heading`; it was changed to use
the heading's `data-summary-size="small"` variant (removed with that dialog, HS2-TK3QFD) and reserve the row on its own form grid. Its
module also imported `native-popover-dialog.css` directly instead of through a CSS `@import`, so it
co-owned the `.dialog-surface` it rendered.

HS2-R9GQJE reran the probe matrix on Kerf 5.0.0-beta.73, with each rule placed in an unrelated
component stylesheet or the markup in an unrelated module. The doctor now reports every case the
former app check enforced:

| Probe                                                                   | Doctor (strict)    |
| ----------------------------------------------------------------------- | ------------------ |
| `.ticket-search-field .own`, `.own:has(.ticket-search-field)`           | `KUI-L019` context |
| `.ticket-search-field svg` (descendant of a sibling's root)             | `KUI-L019`         |
| `.ticket-list-row__category` (literal element class)                    | `KUI-L019`         |
| `.ticket-list-row--list` (modifier of a co-owned block, `KF-D5EY24`)    | `KUI-L019`         |
| `.terminal-ticket-rail__project svg` (hook descendant)                  | `KUI-L019`         |
| `.active-claim-spinner > svg` (uncataloged owner)                       | `KUI-L019`         |
| `.own > svg` over a composed `LucideIcon`                               | `KUI-L019`         |
| `.kui-toolbar > .own` (Kerf class as context)                           | `KUI-L019` context |
| JSX `class=`, raw HTML in a template literal with `${…}`, `className =` | `KUI-L023`         |

Beta.73 also lets the UX demo ownership group own its `.component-stage__event` (`KF-303MPV`),
which removed the suppressions present at that release. Beta.76 introduced the eight documented
`KUI-L022` suppressions above. HS2-R9GQJE deleted the app check
(`scripts/check-css-ownership.mjs`, its test, `css-ownership-allowlist.json`, and the
`css:ownership` script). `npm run lint` now ends with `npm run ui:doctor`.

The rest of this section records the rule and its history. **A component stylesheet styles only
the class blocks its own component renders, plus the native HTML and raw Web Awesome elements that
component authors itself.** "The check" and "the guard" below mean the retired app check
(HS2-EWYDH7). It enforced the rule from its introduction until HS2-R9GQJE, and the doctor now
reports the same cases.

Ownership comes from the TSX sources, not from file names:

- A stylesheet's owners are the modules that import it, directly or through CSS `@import`.
- Two shell stylesheets also own every style-less module in their scope: `src/style.css` owns
  `main.tsx` and `src/app/`, and `src/ux-demo/style.css` owns the demo modules.
- A class block's owners are the modules whose literals render it, including raw HTML
  `class="…"` attributes. When several modules render the same block, ownership goes to the
  stylesheet named after the block, and otherwise to the stylesheet that uses the block as a
  selector root.

The check reports five kinds of finding:

| Kind              | Example                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| ----------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `kerf`            | `.kui-*` classes or `[data-component]` anywhere in a selector.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `foreign-class`   | Another component's block anywhere in the selector, including inside `:has()`. This covers blocks whose name differs from their file (`.ticket-list-row*`) and blocks of components without a stylesheet.                                                                                                                                                                                                                                                                                                                                                                                             |
| `hook-descendant` | An element below a class the component places on another component's root, for example `.terminal-drawer__rail .terminal-tab i` on Kerf `TabBarItem`. It counts even when that element is content this component projected into the child's slots.                                                                                                                                                                                                                                                                                                                                                    |
| `foreign-element` | A classless element subject that also reaches markup another component renders. The JSX tree below the nearest own classed element decides. A descendant combinator over a subtree containing another component (`.ai-conversation__activity svg` over `AIContentLabel`) is a finding. So is a child-combinator element the component never authors, such as the root of `LoadingSpinner`.                                                                                                                                                                                                            |
| `borrowed-markup` | The markup direction (HS2-TM6K9V): a module writes another component's class block into the DOM, so it borrows that component's styles with no cross-component selector at all. Class positions are JSX `class`/`className` (including hook classes on child components), raw HTML `class="…"` strings, `classList` calls, `className` assignments, and `setAttribute('class', …)`. Any `kui-*` class counts too, except the classes Kerf's composition catalog lists as `placeableClasses` (`kui-app-root`). The finding's file is the `.tsx`/`.ts` module and its selector is the class as `.name`. |

The check allows a few things:

- A component's own local components (functions declared in the same module) count as its own
  markup. The check sees through them (HS2-8Z0GCC): a local component's returned JSX, and any JSX
  projected into it, is judged in place as if written inline. So `.x svg` over a local component
  that renders a `LucideIcon` is a `foreign-element` finding like an inline icon. The
  `CorruptTicketInspector` recovery buttons now size their icons with `size="s"` instead of
  `.corrupt-ticket-inspector__actions svg`.
- `*`, `html`, `body`, sibling chains, and `@keyframes` steps are ignored.

A `LucideIcon` gets no allowance, even when the component renders it itself (HS2-4AQJEX). Its `svg`
is Kerf markup like any other child component's, so `.x svg` and `.x > svg` over a `LucideIcon` are
`foreign-element` findings:

- **Size** an icon with its `size` prop: a named step (`xs` 12, `s` 16, `m` 20, `l` 24, `xl` 32) or
  positive pixels such as `size={14.4}`. The prop's `[data-lucide][data-size]` rule outranks
  ordinary app and Kerf slot selectors. Where a Kerf slot already sizes a projected icon, such as
  the `SearchField` trailing help button, leave `size` off so the slot keeps its size.
- **Tint, offset, place, spin, or chip** an icon through an own wrapper element, such as
  `<span class="x__icon">` with `display: flex`. Examples include color, a `margin-top` that aligns
  the icon with text, a `grid-area`, a rotation, or a padded tinted chip. `color` reaches the glyph
  through `currentColor`.
- **Fill** a solid glyph with `appearance="solid"`, never a stylesheet rule. A wrapper `fill`
  cannot reach the glyph because the svg's `fill="none"` attribute stops inheritance. The active
  Up Next stars (row, inspector, composer, workspace header `all` state and its clipped `mixed`
  half) and the Drive options triangle switch `appearance` from state (`KF-RP5W0Z`, `HS2-ZFFCHW`).

`LucideIcon` stays transparent to subjects its markup cannot contain: `.x span` or `.x h2` over a
subtree with an icon is not a finding.

The migration sized about 130 icon renders through `size` and removed the svg rules from 43
stylesheets. Before/after captures of all 83 UX demo components at 1280 and 390 are pixel-identical.

The markup rule's residue at introduction was 15 findings: shell markup in `runtime.tsx`
(`HS2-T35VN7`), four modules that render a sibling's class (`HS2-WP69TD`), and the since-removed dev review
page's raw copy of Kerf Toolbar markup (`HS2-PX4JNP`). `CorruptTicketRow` was fixed first
(HS2-QSR1TG). `WorkspaceHeader` and the app runtime now import the header and heading stylesheets
whose root blocks they render.

HS2-WP69TD removed the four sibling-class entries by composing the owner instead:

- **`TicketPageMore`** (`ticket-page-more.tsx`) is the Load more continuation. The list workspace
  and `TicketBoardColumn` both compose it, and its rule moved out of `style.css`. Its UX demo
  shows the idle and loading states.
- **`DiffToolMissingNotice`** is exported by `TicketCodeReview`, which owns
  `.ticket-code-review__notice`. The change-evidence dialog composes it.
- **`ProviderSetupBackButton`** is exported by `ProviderSetupForm`. It takes the screen's back
  `action`, so the remote-backup screen composes it with its own action. Since HS2-WJ4JDW it
  renders the shared `FlowBackButton` instead of a plain Web Awesome button.
- **The terminal initialization error** is created by the imperative runtime in
  `terminal-viewport.ts`. It renders a centered, compact, wrapping Kerf `Text` alert in the
  terminal foreground color with no stylesheet (HS2-JEJTAD), and TerminalDashboard's error
  viewport still centers it.

Before/after captures of every affected state at 1280 and 390 have identical geometry, computed
styles, and element pixels.

HS2-PNCDAE moved the Empty Trash text action into `WorkspaceHeader` (`EmptyTrashAction`).
HS2-T35VN7 removed the last two runtime shell entries: AppShell now renders the phone view header
through its `mobileView` prop. The Trash action at 1280 and the Queue and Trash phone headers at
390 are identical before and after.

HS2-PX4JNP composed Kerf `Toolbar`, `ToolbarText`, and `ToolbarControlGroup` for the since-removed
dev review dialog's heading row. Its earlier version was a raw HTML copy of their markup. The module wrote
the dialog through `innerHTML`, so it inserted the components' SafeHtml string output. Only the
close button inside the group stayed a literal `raw()` string. The heading at 1280 and 390 is
identical before and after. This fix removed the last seven entries, so the allowlist is now
empty.

Known residue was listed in `clients/web/css-ownership-allowlist.json`, which could only shrink. Each
entry named a file, a selector, an exact count, and a tracking ticket. It was empty when
HS2-R9GQJE deleted the check.

At introduction the check found 122 findings in 115 entries, grouped by area under `HS2-DYAR0S`,
`HS2-PK1C1X`, `HS2-M2W2DP`, `HS2-YNW0B3`, `HS2-7ZGYJY`, `HS2-148B5C`, `HS2-4V4CV2`, `HS2-QM0C3T`,
`HS2-TV78E1`, and `HS2-0X36TX`. For a new finding, fix the selector, give the element its own
class, or configure the child through its props; never suppress it.

UX demo stage styles in `src/ux-demo/style.css` style only demo-authored markup (HS2-TV78E1).
Demo captions, case frames, and copy carry their own demo classes (`__caption`, `__case`,
`__empty-state`, `__copy`, `__detail`, `workspace-settings-preview__title`/`__description`)
instead of element descendant selectors such as `.list-item-demo h2` that also matched headings
and text inside the demoed `ListHeader`, `TicketList`, `TicketCodeReview`, or `Select`. Content a
demo projects into a component slot (the `ListItem` trailing counts) is styled through its own
class too. The guard now reports no `foreign-element` finding in the demo stylesheet; only the
fixed-aspect terminal card rules tracked by `HS2-0X36TX` remain.

The first fix moved `.app-empty` from `style.css` to a component stylesheet and let
the demo render the same empty state as production. The current presentation lives
in `clients/web/src/components/app-empty-state.tsx`. The cross-project stats placeholder
used `AppMessageState` during that migration.

HS2-QM0C3T removed nine of its twelve list, navigation, tab, and popover entries (11 of 14
findings) without changing a rendered pixel or computed style. Each fix gives app markup its own class or uses a child prop:

- **Own classes.** `CommandNavigation` uses Kerf's `ListItem.busy` indicator.
  `ViewNavigation` uses Kerf `List` and `ListActionRow` for its rows. The popover `<nav>`s
  have since dropped their app classes entirely and are labeled `<nav>` landmarks (HS2-HBFXQY). The workspace header's utility buttons carry
  no app class: Kerf's `ToolbarControlGroup` owns their disabled cursor, dimming, and absent hover
  chrome (`KF-FTADQT`, adopted in HS2-0MH5V1).
- **Child props.** `RepositorySummary` and the popover's synchronization values size their icons
  through `LucideIcon`'s `size`. The popover tints them through an app wrapper,
  `.repository-status-popover__sync-icon`.
- **ListItem tokens.** The Errors view row takes its danger tone from ListItem tokens on its app
  wrapper (`data-view-tone="danger"`) instead of a class on the ListItem.
- **Own state.** `CorruptTicketRow` composes Kerf `SummaryRow` in its static `group` mode
  (HS2-MK98R7). Kerf owns the danger rail, list edges, selected surface, warning-icon slot,
  and metadata placement. The nested recovery button owns focus and activation; the app wrapper
  keeps the brief selected wiggle and honors reduced motion. The button sizes to its identity and
  message rather than Web Awesome's native form-control height.

No stylesheet entries from this group remain: HS2-T44PFW removed the terminal zoom entry
(`KF-FTADQT`).

HS2-JVPPVV removed the two spinner entries. `ActiveClaimSpinner` and the project tab busy/opening
spinner pass Kerf `LoadingSpinner` `size` (`KF-PA81HY`) of 16.8 and 12.8 px. Their wrappers no
longer size or reach into the spinner svg, and the rendered spinners are pixel-identical. HS2-WQ8T6B removed the status trigger's
`::part(combobox)` entry by adopting Kerf Select `presentation="inline"` (`KF-V2Y51V`).

HS2-PK1C1X and HS2-M2W2DP cleared the content components' 22 entries. Each fix gives the element
an own class or configures the child through its props:

- `NoteCard`: `note-card__time` and `note-card__footer`.
- `MarkdownEditor`: Kerf EditorFrame owns native source geometry; the app owns preview focus and edit behavior.
- `TicketCodeReview`: an own `compare-prompt` and an icon wrapper for layout. The icon is
  sized by LucideIcon `size` and tinted by its `color` prop (HS2-GQ57YW). Commit-summary rules use child combinators, so a commit body's
  Markdown bold and code keep `MarkdownPreview`'s own inherited tone.
- `ConfidenceCalibration`: `recent-title`, `recent-list`, and `recent-item`.
- The project statistics page composes Kerf `Pane` (`deepInset`), a `kui-content` stack, and an
  `h1` `Text`; it owns no CSS (HS2-3V3JY6).
- `AttachmentGallery`:
  - Its filename is `ToolbarText tone="dark"` in the inverse gallery toolbar; Kerf supplies the
    light text color while `fill` retains long-name truncation (HS2-V5VS0A, KF-7288MD).
  - Its toolbar buttons carry no app class: Kerf's `ToolbarControlGroup` owns their disabled
    cursor, dimming, and absent hover chrome (`KF-FTADQT`, adopted in HS2-0MH5V1).
  - Pressed toggles (Annotate media, the markup tools) set `aria-pressed` in groups with
    `selectedChrome="filled"` and `selectedTone="brand"`; the dark chrome maps that fill to the loud
    brand pair through the public `--kui-color-brand-*-normal` tokens on its own wrappers, so no
    `!important` pressed class remains. The annotation count is a solid info Kerf `Badge` pinned to
    the toggle's corner, and the notes-rail prompts, crop hint, and volume label are Kerf `Text`
    (HS2-5B8FMA).
  - The save-failure StateBanner shows a changed attachment or a failed reload within the gallery,
    with compact pill actions in its own wrapping slot. The gallery catalog specimen exposes
    revision conflict, reload progress, and reload failure after closing the initial preview (HS2-MPVP8H).
  - The video carries `attachment-gallery__video`.
  - Media-control icons use LucideIcon `size` instead of a gallery-wide `svg` rule that also
    reached Kerf's toolbars.
- `AIConversation`:
  - Its header and activity icons use LucideIcon `size`.
  - The activity list and items have own classes, so a summary's Markdown lists keep their own
    presentation.
  - The standalone permission sidecar passes `PermissionRequestPopup layer="flow"` and positions its own separate surface beside or above the chat.
  - Messages are Kerf `ContentItem` chat bubbles (`bubble="end"` + `brand-loud` for the person,
    `bubble="start"` + `neutral` for responses, `danger` when failed); a selectable transcript makes
    them interactive `selectionMode="single"` options activated through `wireContentItems`. The
    embedded drawer header is a `density="compact"` Kerf Toolbar, and the Save/Stop group relies on
    `ToolbarControlGroup`'s own disabled state (HS2-P16J04; KF-M3HJK8, KF-0QDF0V, KF-Y3ZZ10).

HS2-4V4CV2 cleared the dialogs, settings, and forms group (32 entries). Each element those
components author now carries an own class, so the styled subject cannot reach a child component.
Examples are the command editor's `__field`, `__control`, `__hint`, and `__legend`, the provider
form's `__field*`, `__auth-copy`, and `__account-usage`, the not-working and HS1 dialogs'
`__footer`/`__button`/`__cancel`, and the bulk tag dialog's `__choice`. The closing ticket's search
icon uses LucideIcon `size={16}`.

Children are configured instead of restyled:

- The Accounts card header uses the new `ProviderIcon` `size="l"` variant, a fixed 24px mark. The
  icon owns `flex: none`.
- The connection details values wrap their text in an own `__value` span. That span fills the
  stacked row at phone width, rather than overriding the ValueTable `dd` alignment.
- The composer's `__footer wa-button svg` rule was dead and is deleted.

Before/after captures at 1280 and 390 are pixel-identical, with one deliberate exception. The
command editor's `.command-settings-editor__grid label` and `input` rules had leaked into
`LucideIconPicker`, forcing its search field to a grid layout with semibold text. The picker now
lays out as its own stylesheet declares, at the editor's 14px regular field text.

HS2-K9KWJJ then dropped the terminal rail's `.kui-search-field` width override (88), since the
rail's controls Toolbar now sizes the expanded search itself. HS2-402AXQ replaced the project
tab strip's Add-project `wa-button` (and a stale `wa-dropdown` rule) with an app-styled native
`.project-tab-bar__action` button (86): the strip sits beside Kerf's `TabBar`, whose trailing zone
accepts only dormant decoration, so no `Toolbar` owns a control group there. The rules whose
subject is still a raw Web Awesome element are deliberate: `cursor-semantics.css` applies the
cursor policy through documented Web Awesome parts (`wa-dropdown-item` and friends) as
CLAUDE.md requires; `tag-chip.css` kept `wa-tag`'s compact geometry, 16px remove button, and
disabled state until Kerf shipped its removable `Chip` (`KF-PDPAVF`, adopted by HS2-HJEHRW); and `drive-options-menu.css`
styled the raw submenu items until `HS2-2EHD8R` replaced that menu with `PopupMenu` context mode
(83). HS2-AT4AAA upgraded `@kerfjs/ui` to 5.0.0-beta.60, which ships the seven requested
API groups below, and adopted the first two: the workspace header Toolbar takes
`responsive="trailing-priority"` (an expanded search moves to a full second row under the
identity once the toolbar is narrower than Kerf's `narrow` breakpoint, so the app's stacked
grid rules are gone) and `ProjectTab` passes Kerf's `attention` prop, tinting the name through
the public `--kui-tab-bar-item-attention-color` token (78). `HS2-PKPGGZ` adopts the rest. The
current workspace header uses inline search and keeps it on the first row (HS2-NZK4KA).
FloatingToolbar parent gap (`HS2-10KEHN`) persists in beta.60, so the doctor adapter accepts
that version too. HS2-PKPGGZ then adopted the rest of beta.60 and took `KUI-L019` from 78 to 10:
region surfaces and the focus-mode popup layer are `--kui-resizable-region-background` /
`--kui-resizable-region-popup-z` tokens, the drawer restore control is a `placement="inline"`
FloatingToolbar in Kerf's own corner, sidebar and rail inspector tabs use TabBarItem's `icon-only`
presentation (fill allocation centers them; the icon gap is `--kui-layout-item-gap`), and the
inspector scopes `--kui-layout-pill-radius` to Kerf's small radius so icon-only tab corners match
the rectangular track (HS2-1H2KNN); the project
and drawer tab strips configure their inset, chrome, and growth through the `--kui-tab-bar-strip-*`
and `--kui-tab-bar-trailing-flex` tokens, Selects size and style their selected content through
`triggerWidth` and the `--kui-select-selected-*` tokens, list rows and headers use `density`,
`divider`, `multilineIconAlign`, `actionDisabled`, Kerf's `drag-target` state (set by the drag
handler), and the `--kui-list-item-*` / `--kui-list-header-*` geometry and color tokens (app copy
inside a label lives in an app span such as `.ticket-close-dialog__candidate`), the HS1 banners use
`copyLayout="stacked"` / `actionPlacement="below"` and `--kui-state-banner-copy-gap`, the
connection details table uses the `--kui-value-table-row-*` tokens, the UX demo imports Kerf's
document baseline for the app-root height chain, and the Text margin/line-height, toolbar zone,
token-search editor, and overlay max-height rules were dead against beta.60's defaults. The ten
remaining rules are the three Web Awesome ones above plus four residual gaps requested upstream:
the terminal rail's inspector header keeps four rules that balance the Toolbar's leading and trailing
tracks so the ticket number centers on the rail (`KF-R1TFTE`),
the terminal drawer lets an open create PopupMenu escape the region through a CSS `:has([open])`
rule because flipping `contentOverflow` would rerender the open menu (`KF-J55CGB`), the terminal
rail heading needs a ToolbarText step at `--kui-font-l` between `large` and the page-title clamp
(`KF-7JE0F2`), and the reader's tab names need a container-responsive icon-only presentation
(`KF-6EPNA1`).
HS2-S6JQX1 upgraded `kerfjs`, `@kerfjs/ui`, and `eslint-plugin-kerfjs` to 5.0.0-beta.62, which
shipped the four residual requests, and adopted them: the rail's inspector header Toolbar takes
`centerAlign="balanced"` (`KF-R1TFTE`), the reader's TabBar takes `iconOnlyAt="wide"` so Kerf
hides segmented tab names below 832px (`KF-6EPNA1`), the rail heading is a `ToolbarText`
`size="xlarge-fixed"` at `--kui-font-l` (`KF-7JE0F2`), and ResizableRegion/Workbench release
their clipping while a Web Awesome dropdown is open (`KF-J55CGB`), so the terminal drawer's
`:has([open])` rules are gone. Only the three Web Awesome rules remain (3). The FloatingToolbar
parent gap (`HS2-10KEHN`) persists in beta.62. Beta.62 also ships the removable `Chip`
(`HS2-2GYQ6C`), ListItem tones and the caret-free Select trigger (`HS2-1QQGH4`), the
SearchFieldModel additions (`HS2-06Q4MG`), and the scoped Workbench selectors that `HS2-P289N2`
waits on (`KF-JTVA2F`).
HS2-MM9XKW upgraded all three packages to 5.0.0-beta.64 (beta.63 was skipped: its Workbench
overlay `:has()` rules restyled the whole work area on every DOM change and failed the 138-ticket
paint budget, fixed upstream as `KF-FN91ET`). The doctor baseline is unchanged (3 errors); the
FloatingToolbar parent gap (`HS2-10KEHN`) still persists, so beta.63 and beta.64 join the adapter's
version list. SearchField suggestions are now an anchored popover with a rounded (not pill)
radius and leading-aligned rows (`KF-EZRBXH`, `KF-94A4J3`, `KF-3XSD7K`, `KF-KMR9HJ`). The release
also ships the APIs several tickets wait on: the guarded post-commit caret (`KF-DNVMQE`,
`HS2-TNE7V7`) and removal/clear focus restoration (`KF-Q2G9QS`, `HS2-45F8WW`), Workbench
`keepOpenOn` (`KF-5D6T81`, `HS2-5APX20`), the Workbench panel `header` (`KF-ZBW7MS`, `HS2-QQW6CT`),
the PopupMenu submenu race fix (`KF-A388BJ`, `HS2-ZKMCVW`), phone submenus placed outside their
parent menu (`KF-5PZ768`, `HS2-282GTZ`), ListItem tone inheritance (`KF-XD6YH1`, `HS2-C3SPM6`), and
SearchField's own deferred blur collapse through a pointer click (`KF-64W0RN`).
HS2-10KEHN removed the doctor's FloatingToolbar adapter: beta.67's composition catalog lists
FloatingToolbar as a ToolbarControlGroup parent (`KF-QMRNQC`), so the documented composition passes
`KUI-L201` directly and the gate reads the raw doctor report.
HS2-9ME409 upgraded to 5.0.0-beta.67 and drove every Kerf UI doctor error to zero (the budgets
are now 0 for all error and review ids). Beta.67 catalogs FloatingToolbar as a ToolbarControlGroup
parent (`KF-QMRNQC`) and detects rules that reach unclassed descendants inside a component
(`KF-1M836P`). The fixes, all without overriding Kerf: `wa-dropdown-item` keeps Web Awesome's own
pointer cursor; the HS1 dialog styles its own path elements and the HS1 banners rely on Kerf's
stacked copy layout and action-button padding; the ticket-close dialog styles its own project and
title spans; inspector tab and ticket-source trailing icons size through `LucideIcon size`; the
inspector field headers keep Kerf's label line height; and the UX catalog stage is an app-owned
labelled section rather than a width-capped CatalogExampleStack. HS2-G838PZ and HS2-NZT3MT then
cleared every `kerfjs/require-delegate-disposer` and `kerfjs/prefer-attr-selector` warning, and the
doctor gate now budgets warnings as well: every warning id is held at 0 except the 56 `KUI-L401`
wiring findings, which wait on Kerf accepting wiring done once at the app entry (`KF-VXWMM9`,
HS2-Y2QG3G).

HS2-Z3FMEZ replaced that app-owned stage with Kerf's catalog layout. Each converted demo renders
Kerf `CatalogExample`s: the label, the note, `viewport` width/height/frame options, and
`align="glyph"` for bare specimens. Event output goes through the shared `DemoEvent` (Kerf `Text`,
`data-demo-event`), and an entry opts in with `catalogExamples: true`. Component entries then sit
in Kerf's `CatalogExampleStack`. Application-width compositions render their examples directly
until the stack gains a width option (`KF-HKVT5S`), and unconverted demos are hosted in one
full-width `CatalogExample` while the remaining groups move over (HS2-E2MF3K, HS2-9564VE,
HS2-3S654M, HS2-V7SW9T, HS2-CEDWW2, HS2-Y2X87R, HS2-WQ2T92, HS2-98EMHM, HS2-2N33S4, HS2-BG9TBZ).
The `component-stage`, collection, search-field, provider-icon, inspector-panel and code-review
demo CSS was deleted.
HS2-TF76Z2 upgraded to 5.0.0-beta.68 and declared `src/main.tsx` and `src/ux-demo/main.tsx` as
`wiring.entries` in `.kerf-ui-profile.json`, so application-scoped wiring obligations are checked
once per entry instead of in every rendering file, and moved the single page-lifetime
`wireScrollDividers(appRoot)` into `src/main.tsx` (56 to 13 `KUI-L401`). The UX demo now retains
its search-field and workspace-overflow disposers (`KUI-L402`). The residual waits on Kerf
crediting helper calls in modules reachable from an entry and resolving app-owned helpers by
source file (`KF-KWMJMS`), and on Kerf recognizing that `wireCatalog` already installs
`wireScrollDividers` (the UX demo must not add a second instance: two instances on one root loop
forever, HS2-E6AG7W, `KF-XKMC7W`).
HS2-TAZJ0V wires Kerf's `wireScrollDividers()` once, page-lifetime, at the production app root
(`clients/web/src/app/runtime.tsx`). Kerf toolbars draw no divider by default; with the wiring each
Pane header gains its bottom divider (`data-scroll-divider` containing `b`) only while content is
scrolled beneath it, and each footer its top divider (`t`) only while content continues past it.
While the selected host has yet to report, the Project sidebar places its Project list directly
in the Pane's scrollable content slot (HS2-4F4EBG). Once a report makes both sidebar pages
available, Kerf PagedView owns their scrolling and the saved page preference applies.
HS2-8R25B6 upgraded to 5.0.0-beta.66: `WorkbenchPanel` is now a union of a static panel and a
`navStack` navigation panel (`KF-WW33YJ`), so the shell's rails are typed `WorkbenchStaticPanel`. It
also ships `KF-SCS4RH` (Toolbar zone focus rings stay unclipped) and `KF-6P4NAV` (the form-field
SearchField matches Web Awesome's control radius and required marker). The FloatingToolbar
parent gap persists, so beta.66 joins the adapter list.
HS2-DQBAC4 upgraded to 5.0.0-beta.65, which adds `SearchField presentation="form-field"`
(`KF-9QHWR1`, used by the saved-view dialog in HS2-E40KC0). The doctor baseline is unchanged and
the FloatingToolbar parent gap persists, so beta.65 joins the adapter list. `KF-WW33YJ` (Workbench
panel navigation stacks, HS2-FY06N4) and `KF-SCS4RH` (Toolbar zone focus rings) are committed
upstream but not in beta.65.
HS2-G5K1V0 reduced `KUI-L019` (application rules whose subject is a Kerf component or
Web Awesome element) from 102 to 89 with fixes that need no new Kerf API: redundant per-menu
`wa-dropdown-item` cursor rules were removed because `cursor-semantics.css` already covers
them; Web Awesome geometry moved onto app-owned wrappers or containers (the trash-settings
field, the export-collision tag, the project-dialog recovery action, the command AI menu,
a stretching grid for the terminal-visibility filter, and grid footers for the narrow
project-close and repository-setup actions); and two selectors dropped a Kerf class or
attribute they did not need. Every remaining rule needs Kerf API that does not exist yet
and is requested upstream, grouped by component in the kerf store: `KF-XNRXCK` (Toolbar
zone layout and a trailing-priority responsive policy), `KF-9K8PTV` (Select trigger width
and selected-content typography), `KF-8SD2EP` (ListItem/ListHeader geometry, per-part
color, multi-line labels), `KF-E47GAW` (TabBarItem/TabBar icon-only names, truncation, strip
geometry), `KF-96T4HM` (StateBanner copy layout and action placement), `KF-FT9R9M`
(ResizableRegion/FloatingToolbar background, popup overflow, restore placement, inset),
and `KF-GC3RKN` (SearchField, Text, ValueTable, ToolbarText, app-root tokens). The
Web Awesome element rules that remain (tab-bar action buttons, drive-options submenu
items, the tag chip) resolve by composing through Kerf components instead
(`HS2-CSRJ9Y` for menus; `HS2-402AXQ` for the rest). Adoption of the upstream APIs is
tracked in `HS2-PKPGGZ`.

HS2-57MAAH reduced `KUI-L022` (an app class placed on a Kerf component root and styled
by app CSS) from 61 to 33 without new Kerf API. Icon and spinner sizing moved off the
`LucideIcon`/`LoadingSpinner` roots onto app-owned wrapper spans: the wrapper owns the
box (`width`/`height` via `remify()`, `display`, color, and vertical alignment) and its
`> svg` fills it, so no Kerf class or 1em icon root is restyled and the typography test
keeps `font-size` on the Web Awesome scale. Layout-only classes (dialog bodies, settings
lists, toolbar placement, value tables, the notes empty inset, the status menu trigger)
moved onto app-owned wrapper elements; Web Awesome shadow parts are now addressed through
the wrapper's child element (`.ticket-status-menu > wa-select::part(combobox)`). Every
remaining `KUI-L022` finding restyled a Kerf root's own contract.

HS2-VABS08 then reduced `KUI-L022` from 33 to 3. The project tab strip, the drawer's tab
strip, the rail heading/content/view, the attachment gallery toolbar and footer, the HS1
banners, the provider connections card, the command rows, and the code-review header are
app-owned wrapper elements (`display: grid` shells that the Kerf component fills) which
configure the component only through cataloged public tokens (`--kui-toolbar-gap`,
`--kui-layout-*`, `--kui-state-banner-*`, `--kui-list-item-*`). The sidebar Panes
(`.project-sidebar`, `.settings-navigation`, `.terminal-operations-sidebar`) keep their class
as an unstyled hook and stay the shell regions' only children, because Kerf routes device
safe areas only into a sole Pane child; their card chrome lives in the UX demo stage
(`.sidebar-demo-card`). Props replaced the rest:
`Select` `presentation="toolbar-borderless"` and `focusRingOwner="group"` (rail project and
view, mobile project switcher), `PopupMenu` `focusRingOwner="group"` (workspace sort,
HS2-BV9PCH), `ListItem` `divider="after"` (repository
files), and `data-state`-keyed public tokens (visibility rows). The gallery footer is an
app-owned balanced grid whose cells each host a gap-less Kerf Toolbar around one control group,
the zoom FloatingToolbar hangs off a zero-size safe-area anchor, and the provider setup form
used an app-owned responsive grid until HS2-7XX356 adopted beta.62's responsive Kerf `Grid`
(`minColumnWidth`, `KF-18Z9DC`) with a form maximum width that keeps two columns at most. The filled
command rows painted their fill on the wrapper and neutralized the row border tones through the
scoped semantic tokens until HS2-Z5YQWT moved them onto beta.62's public ListItem resting,
hover, and selected tone tokens (`KF-0PKY5K`). The three residual `KUI-L022` findings were
retired by HS2-3J2PX3, HS2-WF3W6A, and HS2-T67Z3N (see above). The workspace sort trigger showed Kerf's icon-and-caret pill (the icon-only
Select contract) until HS2-4ZA33S adopted beta.62's `caret={false}` (`KF-3DX5BX`): the trigger is
again a round 44px action on a `shape="pill"` group, and the expanded search field's floor went
back to 19rem.

HS2-P289N2 rebuilt `AppShell` on Kerf's `Workbench` (merged after HS2-S6JQX1, keeping `KUI-L019` at
3): the
`app-shell.css` rules on `.kui-resizable-region` (panel backgrounds, the focus-mode drawer
lift, restore-corner placement, the mobile overlay height cap, and the inspector's rail
selectors) are gone because the Workbench owns that chrome; the remaining shell rules target
Hot Sheet's own elements or the public `--kui-workbench-popup-z` token. HS2-RWGQWN then removed
`mobile-side-panels.css` (the inspector's own safe-area insets) by letting the Workbench pad
the rail around the inspector's Pane-based card, and its `KUI-L005` profile exception with it;
the shared `SidebarPane` wrapper's forwarded `className` is a reviewed `KUI-L008` exception.

HS2-HJEHRW rebuilt `TagChip` on Kerf's `Chip` (`@kerfjs/ui/chip`), taking `KUI-L019` from 3 to
1: the only remaining application rule on a non-app subject is `cursor-semantics.css`'s
`wa-dropdown-item` cursor policy. The wrapper `span.tag-chip[data-component="tag-chip"]` keeps
the tag identity and disabled flag for tests and delegation, the Chip owns every pixel of
chrome (compact size, quiet/solid/outline appearance, rounded/pill shape, tone, remove
button), and the three former `wa-remove` listeners are click delegates on the Chip's
`remove-tag-chip` action. The catalog records the component's border and padding as `child`
geometry.

HS2-M6B8AD resolved every review finding. `KUI-L006` off-scale spacing was rewritten to Kerf
steps (dev-review overlay, demo caret spacing), a named app token
(`--hs-selected-row-overlap`, the 1px border overlap between adjacent selected rows), or
explicit `remify()` sub-scale geometry (server busy bars). The `KUI-L004` nested-inset and
`KUI-L008` dynamic-class findings were reviewed site by site and documented as exact
per-file `exceptions` in `.kerf-ui-profile.json`: every nested inset is a deliberate card,
chip, badge, field, drop zone, callout, dialog body, or popover surface inside a padded
parent, and every dynamic class expression only composes the component's own app-owned base
class with a BEM state/variant modifier or forwards a consumer-supplied app class (each
rationale names the classes or expressions). New findings of either kind in a file without
an exception still fail the gate.

HS2-EZ1N7Z cleared the last budgeted `KUI-L201` findings by making the workspace header's
control groups real Toolbar zone children (the three documented FloatingToolbar edges remain
adapted, not counted). The workspace-grid rail still places those groups in its own grid
(`HS2-K9KWJJ` tracks composing it through a Toolbar).

The profile's `catalogs` entry points the doctor at Hot Sheet's own catalog extension and
composition extension (`clients/web/kerf.components.json`), so an
app-owned wrapper that renders a cataloged Kerf root (`rendersAs`) is checked as that root
inside Toolbar zones and parent checks instead of counting as an unknown element. The
wrapper's own `parents` stay `any`: the rendered root already carries the listed-parent
requirement, and listing it on the wrapper too makes the rule report the same placement
twice (HS2-N5G6JS).

HS2-FEDDPX removed tests of Kerf's private List/Grid variables and uncataloged tokens,
gave count labels application-owned classes, switched the List demo to a standard gap,
and stopped writing the uncataloged expanded-size variable during live region resize.
The public region size variable still previews drag size; the component's rendered
expanded size is refreshed on the settled render. The remaining beta.58 ownership
findings are tracked by HS2-GTX61Q and its child tickets.
HS2-M78D5A adapts the exact missing FloatingToolbar → ToolbarControlGroup parent edge
in the beta.58 doctor report. It checks the installed beta.58 version, direct JSX parent,
and public Kerf imports,
so all other `KUI-L201` findings still count. Kerf's public FloatingToolbar signature
documents these children and its implementation renders `role="toolbar"`; no extra
Toolbar is added to the app. Remove the adapter when upstream catalogs this edge
(HS2-10KEHN).
HS2-90B8WH composes ticket-view selects through ToolbarControlGroup in Toolbar leading zones
and uses ToolbarText's placeholder for the loading inspector's center zone. Its one
remaining `KUI-L202` finding was TabBar trailing composition.
HS2-GX51F7 uses TabBar's adjacent trailing and far-edge end zones for terminal drawer
creation and hide actions, and gives the TabBarItem catalog example a TabBar parent. It also
removes a consumer rule targeting TabBar's trailing internals; all `KUI-L202` and
`KUI-L203` findings are now cleared.

HS2-NBMT1Q renders every ToolbarControlGroup catalog variant through a Toolbar leading
zone. The eight group variants and their interactions remain available; the doctor no
longer reports their parent composition.

HS2-8D3QSE puts the saved-view token search and repository comparison-side controls
inside Toolbar zones. Their form and review actions remain controlled by the app, while
the group geometry belongs to ToolbarControlGroup.

HS2-KB5YY6 composes the gallery's markup and zoom controls in a footer Toolbar and the
terminal visibility button/select in a compact Toolbar. The gallery retains its centered
markup and right-aligned zoom actions; visibility controls retain their group selection
and fit the dashboard header at desktop and phone widths.

HS2-2TN51D and HS2-RS96EJ give the phone terminal key bar app-owned compact groups. Its More control can
stay sticky in the same horizontal scroll container as the function keys, while the
ordinary row fits the phone viewport and all keys retain their dark treatment.

HS2-FRB545 adds phone terminal copy and paste. `TerminalKeyBar`'s More row gains a Clipboard group
(Copy, Paste) after the modifiers; the drawer focus mode shows a matching Copy/Paste pill beside the
text-size control, and the magnified terminal toolbar adds the same two buttons. `TerminalCopyDialog`
(a raw `wa-dialog` with an app-owned, read-only, terminal-colored native text view) and
`TerminalPasteDialog` (the denied/unavailable fallback with an editable native field) are cataloged
as `terminal-copy-dialog` and `terminal-paste-dialog`, with both paste reasons exposed in the demo.

HS2-HT9ESB adds `TerminalBulkInputDialog`. Kerf DialogSurface owns its modal body and
footer. The multiline TextField names the target terminal, and the footer offers
Discard, Save Draft and Send Text. The selected desktop drawer terminal and the
phone’s focus controls and More Terminal Keys row use the same component. On a
handset, Kerf’s bottom-sheet presentation keeps the footer above the keyboard.

HS2-7HPXCY adds `TerminalFocusSearch` (cataloged as `terminal-focus-search`, composing Kerf `toolbar`,
`toolbar-control-group`, and `toolbar-text`): the phone full-screen terminal's two-line search bar.
Line 1 is a compact `Toolbar` whose stretched center holds a grown, expanded search group with a
non-collapsible `SearchField`, and whose trailing zone holds Exit. Line 2, rendered only while the
field has a query, holds the count as small `ToolbarText` and a borderless icon group with Previous
Match and Next Match. The app owns no CSS for it. Its demo shares the drawer search fixtures and
steps the reported match; the drawer demo's Phone Search example shows the rail's Search button.

HS2-KKP8YJ adds `TerminalEditMenu` (cataloged as `terminal-edit-menu`, composing Kerf
`popup-menu`). It is an app-owned, zero-size fixed anchor (`terminal-edit-menu`) around a
context-mode `PopupMenu` (`data-context-menu="terminal-edit"`). The menu opens where a touch
long-press lifts and has two items: **Copy Text…** (`copy-terminal-text`, Lucide `text-select`) and
**Paste** (`paste-terminal-text`, Lucide `clipboard-paste`). They reuse the HS2-FRB545 actions. Its
`selection` state (HS2-EYR96N) leads with **Copy** (`copy-terminal-selection`, Lucide `copy`) for
the text the press selected. The demo opens both variants from stage buttons ("Long-press here",
"Long-press a word") and reports the action production would take.

HS2-5DHHPV adds a `touchClipboard` prop to `TerminalDashboard`, `FixedAspectTerminalCard`, and
`TerminalDrawer` for touch-first devices at desktop widths. With it, the magnified card's toolbar
shows the Copy/Paste pair, and the drawer rail adds native Copy and Paste buttons to its existing
end `ToolbarControlGroup` (no longer `single`) while a terminal is selected.

HS2-8NQRJB gives the phone magnified terminal toolbar more identity room. In mobile chrome the
identity shows the terminal name with the project as a subtitle (`terminal-tile__identity-project`).
The separate open-in-drawer button is omitted there because More actions → Open and the identity
already carry that action. Desktop magnified toolbars keep the single-line `project › terminal`
identity and the open-in-drawer button.

### Public dialog compositions (HS2-XB41PF)

`BulkTicketDialog` and `TicketLinkChoiceDialog` use shipped Kerf `DialogSurface` around raw Web Awesome
modal shells, `Text` for copy, `List` for vertical rhythm, and `Row` for action groups. Exact-match choices
use multiline `ListItem` rows with ticket title and wrapping connection/project metadata below the slug.
Each activated row retains its exact match key, project id, qualified ticket id, status, and delegated
action. Bulk tag suggestions retain their delegated choice action; tag submission, deletion, cancellation,
Trash busy/error state, and native modal dismissal stay application-owned. Neither adapter needs CSS.

`ProjectCloseDialog` composes its warning through `StateBanner`, its scrolling resource list through
`List`/`ListHeader`/`ListItem`, consequences and errors through `Text`, and its footer through wrapping
`Row`. Kerf beta.88 `DialogSurface` owns its 832px resource and 480px empty-state preferred widths,
16px desktop and 8px phone viewport gutters, zero body inset, and the phone dynamic-viewport height
cap (`KF-E2J9ND`, `HS2-FXAAA6`). Kerf beta.107 `describedBy` links the running-resource summary
to the dialog only when it exists (`KF-JNV47V`, `HS2-1E6HE7`). The remaining stylesheet owns the
asymmetric resource/preview tracks and the terminal preview's public canvas aspect/inset contract.
The read-only `AIConversation` and `TerminalPreview` keep their own rendering and styles.
