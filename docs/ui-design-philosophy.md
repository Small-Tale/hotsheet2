# Hot Sheet UI conventions

Kerf UI owns the shared interaction conventions and design philosophy. Read the
installed `@kerfjs/ui/docs/interaction-conventions.md` and its linked
`design-philosophy.md` before composing a Hot Sheet surface. The installed
`@kerfjs/ui/ai/component-catalog.json` and Hot Sheet's
`clients/web/ai/component-catalog-extension.json` define component selection and
geometry ownership. This file records Hot Sheet decisions and ticket evidence; it
does not fork Kerf's guidance.
The [Kerf consumer fitness audit](https://github.com/brianwestphal/kerf/blob/main/docs/kerf-consumer-fitness-audit.md#hot-sheet-2-adoption)
tracks upstream gaps and Hot Sheet adoption work against a dated source snapshot.

## Product decisions

- The launch screen and its boot failure phase are static, inline-styled document
  markup with a native Reload button, not Kerf components (HS2-EXADES, HS2-C10P75).
  They paint before any script or stylesheet loads, and the failure phase exists for
  the case where the application bundle itself (Kerf included) could not run. Once the
  bundle runs, a start failure uses the Kerf `BootFailureScreen` instead. See
  [06-clients.md](06-clients.md).
- Use the ticket's qualified provider identity for actions and links. A list row
  and board card share one ticket-summary contract; provider capability determines
  whether an action is enabled. See [06-clients.md](06-clients.md) and
  [ux-components.md](ux-components.md).
- `Needs review` names feedback-needed state. Live AI work is signaled by a
  renewable claim, while `Started` and `started_phase` are durable ticket state.
  Keep those meanings distinct in badges and timelines.
- Ticket text editing deviates from Kerf's "Text, state, and continuity" section,
  which persists routine edits after a short debounce (HS2-RE1PS6). Hot Sheet
  never writes to the server while the user is typing, so one editing session makes
  one write and one Git commit instead of one per pause, and nothing this client
  typed can return as "their" version. Keystrokes update the controlled draft and,
  after 150 ms, a local recovery copy keyed by project, ticket, and field that keeps
  the edit-start value. One server write follows blur, page hide, or an explicit
  finish, merged against that value. Reopening restores an unsaved copy; discrete
  edits such as tag chips save immediately. See [06-clients.md](06-clients.md)
  §6.3 for the full contract.
- Ticket cards deviate from Kerf's "Lists and selection" rule that a row's secondary
  actions appear in a visible "…" menu as well as its context menu (HS2-NVS12M,
  maintainer choice "Reader actions only"). List rows, board cards and milestone
  inspector cards keep their context menu (right-click or the keyboard context-menu
  key) and gain no "…" button, which keeps their density. On touch, where iOS and
  iPadOS Safari fire no `contextmenu` on long-press, tapping a card opens the ticket's
  reader. Its Status, Category, Priority and other controls are the route to the
  card's single-ticket actions. Multi-select bulk actions stay pointer and keyboard
  only on phones.
- Selectable settings lists take the same deviation (HS2-CK4088, HS2-D66S3D, maintainer
  review HS2-3WS0Z5 #2 and #3). Their rows have no "…" button. The workspace toolbar's "…"
  is the visible route to the actions for the page's primary selection, and it names that
  selection ("More Actions for Selected Groups"). The same menu opens from a right-click and
  from the keyboard context-menu key. A page joins through `settings-selection.ts`,
  `settings-selection-state.ts` (`SELECTABLE_SETTINGS_PAGES`) and `wireSettingsSelection`,
  and renders its rows in the shared `SettingsItemList`. Ticket groups is the first page;
  App Settings › Projects, Devices and Notifications and Settings › Commands follow (HS2-622N6C,
  HS2-6348BN, HS2-Q10YY2, HS2-8VAEM7), as do AI tools › Backup AI Providers (HS2-ZXPBRX), Ticket sources (HS2-PWVG2Q) and Permissions › Remembered answers (HS2-KEMJYW), whose modal all-answers dialog carries the same "…" in its header. Milestones
  keeps its cards and its one selected card, which fills the inspector; the toolbar's "…" opens
  that card's own menu (HS2-S0AC2V). Orchestration › Templates follows (HS2-0HST1D), and
  Orchestration › Projects shares its page (HS2-H9ZRQM): the chosen project row and the
  Templates selection exclude each other, so the toolbar's "…" acts on and names whichever
  holds the selection, and for a project opens that row's own actions. Interim, Kerf "Lists
  and selection": the Projects `TreeList` keeps Kerf's row menu trigger, because Kerf's
  trailing menu is also what gives tree rows their right-click and Shift+F10 menu; drop it
  when Kerf ships a context-only trailing menu (KF-T8QRZ5, HS2-DQM7J5). Pages that list this computer's things rather
  than one project's join `APP_SCOPED_SETTINGS_PAGES`, so their selection is kept once for the
  app. HS2-JK2XD0 tracks the remaining pages. A page that holds several kinds of row keeps
  one selectable page with an id prefix per kind and offers batch verbs per kind
  (Devices, Notifications).
- Interim, Kerf "Actions, feedback, and dialogs": the maintainer decision (HS2-JK2XD0) gives
  a page with several kinds of item one toolbar add pill with a menu. Kerf has no pill-shaped
  menu trigger that the toolbar accepts (KF-MN8PV8), so App Settings › Notifications shows two
  pills, Add Channel… and Add Rule…, as Settings › Commands does (HS2-Q10YY2), and Settings ›
  Orchestration shows Add Project… and New Template… (HS2-H9ZRQM). Add Project… is a pill
  Button that opens a context `PopupMenu` below itself, as the toolbar's "…" does, so it
  lacks a menu trigger's `aria-haspopup` until KF-MN8PV8. Replace them with one pill when
  KF-MN8PV8 ships.
- Correcting a note's metadata (timeline summary, type, confidence, response link)
  deviates from the blur-save rule above and from Kerf's "Actions, feedback, and
  dialogs" preference for direct editing (HS2-K7CZR2, maintainer decision A). The
  `NoteMetadataDialog` keeps explicit Cancel and Save, because each field is a
  deliberate correction of AI-written data that marks the note human-edited, and one
  dialog serves all four corrections. Nothing saves until Save; Cancel and Escape
  discard.
- Minimized ticket readers (HS2-Q8WF64, signed off as design C) follow Kerf's Actions,
  feedback, and dialogs defaults: a reader is modal only while it is restored, and Close All
  confirms only when a draft would be lost. Minimized tickets sit in the workspace's existing
  floating cluster (`FloatingToolbar` with a `ToolbarControlGroup`, a corner `Badge`, and a
  `PopupMenu`), per project tab, with Lucide `minus` for Minimize and `layers-2` for minimized
  tickets everywhere. Pressing Minimize keeps an unsent note as a draft instead of finishing it,
  the one exception to the note composer's finish-on-blur. Motion is an app-owned stand-in card,
  because the reader dialog is Kerf's and lives in the top layer. ⌥⇧⌘M minimizes or restores,
  since ⌘M is the OS window's. Each reader's menu row is its ticket number, with the title as
  the item's `description` and the title plus draft as its `accessibleDescription`
  (HS2-E7AR4S). See [06-clients.md](06-clients.md) §6.3.
- Permission decisions remain visible across projects. Their automatic timers are
  explicit per-project choices and pause when hidden. See
  [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.7.
- Use Lucide through the shared icon renderer on every client; each actionable
  context-menu item carries an icon. See [design-guidelines.md](design-guidelines.md)
  §9 for platform-specific Hot Sheet decisions.
- The Workers workspace view (HS2-T7EVFD, HS2-E9SR7R) uses one column per observed
  worker, with the integrator first and supported background agents adjacent to
  their named parent. Phone columns page like the ticket board. Separate offered,
  live, planned, handoff, and remote CI states; label disconnected retained work
  Unresolved and unknown source coverage as unknown. Keep the shared ticket
  summary and inspector activation. The shared workspace sort orders tickets inside
  each worker group (no Status sort, Planned next keeps plan order, HS2-YCYXQ3), and the
  workspace search filters those tickets while every column stays (HS2-N7T4HV). See
  [06-clients.md](06-clients.md) §6.3 for the accepted design and implementation owners.

- The Orchestration view (HS2-J89JC7, signed off on HS2-HSMH2Q) is the production ticket
  board read as a timeline of dependency waves, newest on the left and Done on the right,
  with each column's cards grouped by project. Its cards are other projects' tickets: they
  keep the shared ticket summary, gain its orchestration line (state, placement, goal),
  and select plan steps rather than tickets of this project, so the ticket collection's
  context menus and group menus stay out of the view. See
  [26-orchestration-projects.md](26-orchestration-projects.md) §26.26.

- Browser-native `window.prompt` dialogs are unsupported in the desktop shell. Use in-app
  input flows; the terminal drawer's unnecessary message action was removed (HS2-JVSFES).
  The remaining filename, command-group, and AI-launch prompts use controlled in-app inputs
  (HS2-WMZ6Z5). ESLint now rejects every native `alert`, `confirm`, `prompt`, and
  `window.open` call (HS2-ECT6FE); see [tauri-desktop.md](tauri-desktop.md).
- **Action feedback is a toast, never an inline line (HS2-1K6122).** The maintainer's
  explicit rule, after the same bug recurred several times: the outcome of an action a
  person pressed (success, refusal or failure) is announced through the app's one toast
  path, `showToast` in `app/runtime.tsx` (passed to features as `showToast` or
  `notify`), never as a status or message line inlined on the page. This is the project
  decision beside Kerf's "do not use a toast as the only record of failure": a failed
  action is toasted _and_ keeps any persistent record its surface already has (an error
  line, a state banner, a field's error), so the failure is never only transient. Inline
  live regions stay for what is not an action's outcome: loading and progress, a read or
  load failure, a dialog's own submit and field validation, and live state. A refusal says
  why in words and what to change, never a bare code (HS2-8Z9VHH,
  `clients/web/src/orchestration-refusals.ts`). The `HS2-1K6122` case in
  `clients/web/src/eslint-policy.test.ts` fails on a new inline success line and pins
  the remaining inline message regions in a list that only shrinks (`HS2-M4P3QM`). The
  toast stays the app's own host until `HS2-E4F1WM` moves it to Kerf's toast.
  Terminal History and Automatic Grouping restore the last confirmed value after
  a refused save and keep its reason beside the switch (HS2-Q9PNG0). A read
  failure is announced in place and the refused-save reason survives refresh
  until the next save attempt.
  Permission Rules retains the bulk counts and any failed selection through list
  refresh and its list-only Retry (HS2-HBAEMM, HS2-9YVX6Q, HS2-7PW7R2).
  An action is announced once when the write settles. A later list read reports
  failures inline and keeps the last confirmed answers visible.

- A question before an action that undo cannot cover uses the shared in-app
  `ConfirmationDialog` through `createConfirmation().request(...)` (HS2-6S1346), never a
  per-feature dialog. Erasing a gallery annotation asks nothing, because markup undo and
  Discard Changes cover it; withdrawing an AI rating confirms because it drops the
  explanation, and declining edits the feedback instead.

- Application banners above the workspace (setup warnings, Codex hook review, update and
  source notices, repository size, paused notifications, Hot Sheet 1 migration, and the
  connection banner) use one inset treatment: Kerf's rounded `StateBanner` inset by a
  Kerf `List` (`controlInsets="t"`) on the header surface, through `ShellBanner`
  (HS2-YCB15Z). Every banner sits 8 px from the slot's sides and top, stacked banners are
  8 px apart, and the slot ends 8 px below the last one (HS2-GXJTSE); a policy test in
  `eslint-policy.test.ts` keeps every banner in the slot on that inset. No banner is a flush
  full-width strip.

- A `StateBanner` whose detail is computed (a server or validation message, or an
  interpolated sentence) sets Kerf's `copyLayout="stacked"`, so the detail wraps
  instead of ending in an ellipsis at phone width (HS2-4JRM43, HS2-NRDDPY). The
  default inline layout stays for constant short details. `kerf-ui-profile.test.ts`
  pins the rule.

- Project tabs and terminal drawer tabs never ellipsize to make room (HS2-MDJCV9, maintainer
  decision). Each tab takes the width its name and icons need through Kerf's public
  `TabBarItem nameOverflow="visible"` with no `labelMaxWidth` or `nameTruncate`, and the strip
  scrolls freely with its edge marks. Neither the project nor the drawer strip uses Kerf
  `snapTabs` (maintainer, HS2-6CY096): snapping felt choppy, snapped a scroll back, and jumped a
  selected tab to the strip start. A clipped selected tab is revealed at its nearest edge, and
  a wholly visible one never moves the strip (HS2-R7ATJS). The drawer strip uses Kerf's `TabBar allocation="content"`
  (KF-NC70QT), so a drawer tab wider than its whole strip keeps its width and pans
  (HS2-RDF0YF); the project strip does too (HS2-JS47HP). `kerf-ui-profile.test.ts # HS2-MDJCV9`,
  `# HS2-RDF0YF` and `# HS2-JS47HP` pin the rule.

- App Settings → General offers a **Theme** choice (HS2-EFTHS6): Auto (the default,
  following `prefers-color-scheme`), Light, or Dark, per browser in
  `localStorage hotsheet.theme`. This is a maintainer-requested departure from
  following the system only. A pinned choice uses Kerf's root appearance scope
  (`.kui-light` / `.kui-dark` on `<html>`), never app color overrides. Each choice
  shows a stylized Hot Sheet window in that scheme, after news-cloud2's Appearance
  picker. The tiles are Kerf's `RadioGroup presentation="tiles"` (`KF-C29WJ9`,
  HS2-VW7JVV): Kerf owns the native radios, frame, selected ring and check, and
  focus ring; the app supplies only the artwork (`theme-tile-art.tsx`).
  The pin also reaches the chrome outside the document (HS2-15W35F). Both
  `theme-color` metas keep their `prefers-color-scheme` media queries; a pinned
  choice gives both the pinned scheme's color (`#ffffff` or `#1c1c1e`), so the
  browser toolbar and an installed web app's title bar match whatever the system
  is, and Auto restores each meta's own color. In the packaged desktop app the
  main window's native theme (macOS title bar and traffic-light area) is set
  through Tauri's `set_theme` with `light` or `dark`, and Auto passes `null` so
  the window follows the system again. The launch-origin capability grants only
  `core:window:allow-set-theme` for this; a browser or a debug desktop build
  without that capability skips the call.

- A drawer tab whose orchestrator-started session may wait on a first-run question
  (`tool_ready: false`) carries the glance surfaces' waiting-on-you glyph (Lucide `hand`,
  `pop` tone) as its trailing status, below a halt or exit and above the Hot Sheet
  connection mark (HS2-G2X7RT). It reuses that state's icon instead of adding one; see
  [26-orchestration-projects.md](26-orchestration-projects.md) §26.16.

- Ticket groups ([35-ticket-groups.md](35-ticket-groups.md)) follow Kerf's Lists
  and selection defaults with no deviation: the group header's commands open from
  a `ListHeader` `overflowAction` button and from its context menu, and the title
  aligns with the ticket rows through `leadingEdge="summary-row"` (HS2-HKXSB1).

- Manage Workspace Visibility's **Show minimized** (HS2-W1XEH7) is a Kerf `Checkbox`, not
  the `Switch` Kerf recommends for a setting that applies at once. The maintainer asked for
  a checkbox beside Hide Listed / Show Listed. It applies immediately and is remembered per
  workspace, like the rest of the dialog's visibility choices.
- Settings switches trail their rows (HS2-MPWBX4): every shipped Kerf `Switch` sets
  `labelPlacement="start"`, so the label and hint lead and the track sits at the row's inline end
  (Kerf `switch.md` Geometry). The label text, not the track, lines up with the page's text column
  (HS2-9DY7Q8). Rows in a Kerf grouped `List` (Automation's Group new tickets, host health disks) are
  static `ListItem`s whose label and description lead; their `Switch` takes `labelPlacement="hidden"`
  in `trailing`, after the row's own command (a disk's Forget), so every track shares one column at
  the row's end (KF-CQYM8J, HS2-5F2DF7). Automation's rule rows are selectable, and a selectable Kerf
  row cannot hold a Switch (KF-78V29D), so they show an On or Off `Badge` in `status` and turn on and
  off from their selection menu (HS2-549969; HS2-K64NXN revisits when Kerf ships the row). The source policy test
  `HS2-MPWBX4` rejects a shipped `Switch` with neither placement; catalog harness toggles in
  `ux-demo/` are not settings rows.
- The shell's regions never disappear with the selected project's state (HS2-H0QGK7). A tab
  that is unavailable, still opening, or whose remote server is unreachable keeps the sidebar,
  inspector, toolbar, and terminal drawer at the user's sizes: rails show a Kerf `EmptyState`,
  and project controls are disabled with the reason as their tooltip rather than removed.
- The unavailable project's main panel names the cause, never a raw system error (HS2-ZKAVZZ).
  The pure `project-unavailable-cause` module maps the error to a title-style `EmptyState` title,
  a sentence-style next step, and which of Retry and Close Tab is primary; the raw error and root
  sit in a compact `Disclosure` (Technical Details) inside the empty state. Server-unreachable
  copy reuses the H0QGK7 region title Server Unavailable, and an unrecognized error reuses
  Project Unavailable.
- Phones (viewport < 1024px) present the work area as a navigation stack (HS2-AZTESX) on
  Kerf's Workbench `compactNavigation` (KF-CD05D5), as Kerf's app-layout table prescribes for a
  Workbench on smaller classes, instead of a right-rail overlay and a separate reader modal. The
  maintainer's decisions (note 01M8FZXE33Q4ZN1K7ZDQ3SZ19F): a linked ticket pushes at any depth
  and names its other project; Minimize is dropped on phones and drafts survive Back through the
  draft store, while readers minimized on a desktop still restore by pushing; a row tap resets the
  stack to the list plus that ticket; the breakpoint stays the app's own 1024px (rendered as
  `compactNavigation.active`, so it never disagrees with the rest of the phone layout); Back keeps
  the selection and scroll, and multi-selection never pushes; the orchestration card, settings
  project, machine, and unreadable-ticket details push while the notification and
  unavailable-project placeholders and the Workspace Grid ticket rail are dropped.
  - **History entries.** Beyond Kerf's Back, each pushed view adds a same-URL browser history
    entry whose state records its depth, so browser and Android Back and the iOS edge swipe pop
    the stack. Kerf's Back goes through `history.back()` so the two never drift; a reload or
    Forward into a closed view settles on the restored stack. This was the maintainer's choice
    over Back-and-Escape only.
  - **Terminal push.** The maintainer also chose to push a terminal as its own full-screen view
    from a ticket's live-claim or session control; until that follow-up lands, the terminal
    drawer stays docked under the stack at every depth.
- The body font is the platform UI font, set once through Web Awesome's public
  `--wa-font-family-body` token in `clients/web/src/hot-sheet-tokens.css`, which Kerf's
  `--kui-font-sans` and document baseline read (HS2-85H820, maintainer choice "Narrower
  Linux font stack"). The stack lists `-apple-system`, `BlinkMacSystemFont`, `Segoe UI`,
  `Ubuntu`, `Cantarell`, `Noto Sans`, `Liberation Sans`, `system-ui`, and `sans-serif`.
  macOS and Windows keep the face `system-ui` gives them, and Linux gets its desktop font
  or a narrower installed font instead of DejaVu Sans, which `system-ui` resolves to and
  which sets text about 15% wider than the fonts the layouts are calibrated against.
  `src/theme.test.ts` pins the stack; no stylesheet declares its own sans-serif stack.

## Collections

Kerf rebuilds a mount's whole template on every render pass. A keyed `each()` memoizes each
row, so an app pass that changes nothing in a list skips its rows (Kerf's render docs, §4.5
"What a re-render costs", summarized in the installed `kerfjs/CHANGELOG.md` under KF-6YWB4V;
Kerf closed KF-46KCJQ as works-as-designed instead of adding a memoized subtree boundary). Hot Sheet applies that guidance (HS2-7PRNC5):

- A collection that can grow without bound, or that is on screen during frequent app passes
  (anything visible while an AI turn streams), renders through a keyed `each()`. The ticket
  list and board rows were first (HS2-49RW6Q).
- A JSX `.map()` stays only for a bounded small set, a constant structural array (Kerf's own
  rule, since `each()` stops tracking the signals a constant row reads), a list rendered only
  inside an open dialog, menu, settings page or secondary view, the frame around keyed rows,
  the unkeyed fallback of a keyed list, or a demo.
- `clients/web/src/each-collection-policy.test.ts` pins every JSX `.map()` collection per
  `file#function` with its count and one of those reasons, or a `follow-up HS2-…` slug. A new
  site fails the test until it gets an `each()` or a recorded reason.
- Open conversions: the AI conversation transcript (HS2-P5FKWX), ticket notes, timeline and
  attachments (HS2-0BGD46). The Workers columns and Jobs list were measured and stay `.map()` as
  `bounded` by their caps (HS2-SXAJFJ, docs/22-ui-responsiveness-profile.md). Kerf's `each()`
  replaces a changed row's node instead of morphing it (KF-QA5GRS), so a keyed row that changes
  every pass, or that holds focus, needs measuring and focus checks before it converts.

## Hot Sheet ticket lessons

Kerf's house grammar carries the general rules. These ticket clusters explain
where Hot Sheet's own compositions exposed them:

| Hot Sheet evidence                       | Local lesson                                                                                                     |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `HS2-AYSQ1C`, `HS2-M3CDNG`, `HS2-GGE650` | Ticket updates interrupted an open workspace; preserve draft, focus, selection, and scroll through live changes. |
| `HS2-3QXHF3`, `HS2-8H7F72`, `HS2-W3FDPM` | Restore project view, pane size, and unfinished ticket edits at their own scopes.                                |
| `HS2-VW5EW4`, `HS2-R2FGZ5`, `HS2-Z0M2VV` | A demo action passed while its shipped parent composition was inert; exercise both.                              |
| `HS2-RN6X3E`, `HS2-SWC9E4`, `HS2-MVJ85W` | Menus and dialogs needed shared placement, focus, and dismissal behavior in the actual shell.                    |
| `HS2-CSYQHX`, `HS2-E2AZ2N`, `HS2-N718B0` | Ticket lifecycle copy confused unknown, empty, busy, and done states.                                            |
| `HS2-7CTQJC`, `HS2-CV0J2E`, `HS2-E729WG` | Focused fixes changed neighboring behavior; preserve established affordances outside the request.                |

The Kerf review protocol is in `@kerfjs/ui/docs/interaction-conventions.md`.
Hot Sheet's required rendered browser pass, viewport coverage, and ticket evidence
are in [AGENTS.md](../AGENTS.md).
