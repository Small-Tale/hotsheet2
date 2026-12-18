# 34 · Glance surfaces: standby, sidebars, and stats (HS2-3AA1N7)

**Status: partial.** Each section states its own status; §34.7 (grid sidebar pages) is shipped. It records the design the maintainer
approved on the planning ticket HS2-CT5EWR over four rounds of annotated mocks, so the implementation
tickets reference one requirements source instead of ticket notes. Each requirement names the ticket that
builds it (§34.11). When a ticket ships, update its section's status here and in
[README.md](README.md).

A **glance surface** answers "is everything fine, and if not, which project needs me?" without the user
opening a ticket or a terminal. There are five: standby, the project sidebar, the workspace grid sidebar,
the Stats page's Right now section, and the away digest shown on leaving standby.

All mocks named below are attachments on HS2-CT5EWR. They were made by injecting the proposed regions into
the real `/ux-demo?component=app-shell` screens with synthetic fixtures; the mock generator scripts
(`hs2-ct5ewr-mock-generator*.mjs`) are attached beside them.

## 34.1 Dark-cockpit principle

When everything is fine, a glance surface is quiet. Brightness, tint, and motion mean that something needs
attention, and nothing else earns them.

- Normal states render dim or neutral. A problem state brightens only the row, chip, or callout that
  carries it; the rest of the surface stays as it was.
- Standby is dark red on solid black. It encodes severity by brightness and glyph shape, and uses **amber**
  (low in blue light) for alerts. Amber was approved with mock `m5`.
- **Likely-critical conditions keep a full-width callout**, even on a compact surface (for example a disk
  about to fill). This size was approved with mock `m1`.
- Host conditions show one "all normal" line until a threshold is crossed, then one callout per crossed
  condition (§34.8).

## 34.2 Live-state vocabulary

Every glance surface uses the project states that notifications already use
([32-notifier-plugins.md](32-notifier-plugins.md) §32.8.1), plus one new state. Standby, the sidebars,
Stats, and phone notifications therefore always agree.

| State          | Meaning                                                                                                                                                                                      | Source                 |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------- |
| Active         | At least one ticket in the store holds a live claim, or an AI session worked without a claim within the grace (HS2-PPZQX9).                                                                  | §32.8.1 (shipped)      |
| Stopped        | The last claim was released and no new claim appeared within the grace. Stopped-as-expected rows render dimmed.                                                                              | §32.8.1 (shipped)      |
| May be stuck   | Claims are held but nothing progressed for the idle window.                                                                                                                                  | §32.8.1 (shipped)      |
| Stalled        | A claim's lease expired without renewal and nothing progressed since (HS2-PPZQX9).                                                                                                           | §32.8.1 (shipped)      |
| Halted         | A terminal whose worker holds a claim reported a halt.                                                                                                                                       | §32.8.1 (shipped)      |
| Waiting on you | A Started ticket waits on an unanswered feedback request. Review flags, review requests, and tickets outside the Started column never count (HS2-JGW031). Needs you counts the same tickets. | HS2-JTTQMY, HS2-JGW031 |

Two **stuck causes** refine May be stuck and Halted so a surface can say why nothing is happening
(HS2-EGKKA0; the data ships in the live state as `activity.causes`, §32.8.4, and no surface renders it yet):

- **Usage-limit pause:** an AI tool reported a usage or rate limit. When the tool reports a reset time, the
  surface shows the resume time in place of a stuck state. When it does not, the reset is unknown and the
  surface says "paused at a usage limit" without a time. This extends the `terminal_halted` signal.
- **Awaiting input:** a terminal session waits at a permission or approval prompt. The surface links
  straight to that terminal.

The state word does not change for a cause, so notifications and clients keep one vocabulary; a surface
shows the cause's text in place of the word it refines.

## 34.3 Live values, rates, and gauges

The per-store live state model (HS2-JTTQMY, design only) is the one data source for every glance surface.
For each store it carries the state above and:

- the time of last progress, using the idle detector's progress definition;
- live claims with ticket, phase, and ETA overrun;
- workers live versus expected;
- `main` CI status;
- two rates, each with a rolling 24-hour peak (HS2-7CS5A4; designed as 30 days).

Queue runway (the ready Up Next count and an ETA-based estimate) was removed from the model and every
glance surface (HS2-5A83MR).

The rates are:

- **Fresh tokens per minute** (HS2-ZBP3G1): new input, cache writes and output; cache reads are
  excluded ([14-metrics-interface.md](14-metrics-interface.md) §14.2). Every gauge names it
  "Fresh token rate" in its title and accessible name, and the resource card's accessible name reads
  "fresh tok/min". The 24-hour peak book stores the fresh peak under a new key, so peaks recorded
  before the change, which counted cache reads, are ignored and rebuilt from the retained events. The
  rate comes from the metrics usage events ([14-metrics-interface.md](14-metrics-interface.md)) that each
  project's terminals record in that project's own store (HS2-B4EQ87). Claude and Codex
  terminals record per model response while a turn runs (HS2-SSMDQ1, HS2-CYHAWB). A turn the server's
  opt-in driving loop runs moves its ticket store's tokens per minute when the turn's usage is recorded (HS2-P37AH7).
- **Tickets updated per hour:** distinct tickets with a progress write in the last 60 minutes. **Claim
  renewals do not count**, matching the idle detector (§32.8.1), so a session that only renews looks idle.

**Gauge semantics.** One glance gauge component (HS2-CVE3SK, design only) implements the speedometer HS2-PZPD83
asked for: a needle rotating over an arc, scaled to that value's own 24-hour peak, and pinned at the end of
the arc above the peak.

- **Blue = tokens/min, green = tickets updated/h**, from Kerf tone tokens. On standby both are dark red.
- **Full variant:** value and unit inside the dial. Used on Stats Right now and, very large, in standby.
- **Bare variant:** arc, fill, and needle only. Value, unit, and 24-hour peak are in the title and the
  accessible name. Used at chip height (about 38 px) in the compact project sidebar and at about 84 px on
  the grid sidebar's gauge page.
- The needle animates only when the value changes and respects `prefers-reduced-motion`.

**Scope** follows HS2-PZPD83: on a project tab a surface shows that project; on All Projects or the
workspace grid it shows all projects. **All projects** always means the projects whose tabs are open in
the app, never every store the server hosts or has ever loaded (HS2-JGW031). Standby always shows all
projects (§34.5).

**Delivery.** The model is pushed over the existing WebSocket change stream with cursor replay. There is no
fixed-interval client polling. The server rebuilds every project's model at least once a minute and pushes it
when it changed, so a quiet project decays to zero rather than freezing at its last rate: no progress is an
important signal (HS2-MHW3SX). Clients compute ages locally from timestamps, and local display timers never
issue requests.

**Restarts.** A server restart does not zero the model. Tickets updated, the active period, and halts are
kept per store in machine-local `metrics/local/live-state.json` and restored best effort,
falling back to what the tickets record themselves (HS2-MHW3SX, [32-notifier-plugins.md](32-notifier-plugins.md)
§32.8.3).

## 34.4 Compact-surface rule

Compact glance surfaces show **glyphs, gauges, and raw numbers only**. Every explanation, unit, and
duration goes in the hover title and the accessible name, never on the face. For example, "no progress for
34 minutes" is the title of a May be stuck glyph, not visible text. Chips and rows appear only when they
have something to say. The full-width callout for likely-critical conditions (§34.1) is one exception. The
`main` CI chip is the other (HS2-505PHC): a bare spinner glyph read as an unexplained countdown, so its face
names it in a word or two plus a clock while it runs (`CI · 1:05`, `CI · queued`, `CI failed`, or
`Platforms · 3:10` beside other runs; §34.6). A
Jobs sidebar chip that shows progress follows the same labelled-chip rule when it is built.

## 34.5 Standby (HS2-EQVZTZ, shipped)

The original request on HS2-CT5EWR. Mocks: `m4-standby-all-clear-desktop`,
`m5-standby-attention-desktop`, `m6-standby-phone-project`.

- **Entry:** after no direct human interaction for a threshold. An app-level setting turns it on or off and
  sets the thresholds; the setting has CLI and REST parity like other app settings. A **moon** button
  beside the left sidebar rail's collapse toggle forces entry (approved with `m1`).
- **Exit:** any click, tap, or key.
- **Display:** solid black background; a very large dark-red full gauge for tokens/min; the count of
  tickets updated in the last 60 minutes; a clock; a dim per-project state strip; and a freshness line that
  says when the change stream has dropped, so a frozen screen never looks healthy.
- **Alerts:** Stalled, Halted, and Waiting on you show an amber callout and light that project's row in
  the strip (`m5`). Nothing else brightens.
- **Scope:** always all open projects, whichever tab or page it was entered from (HS2-JGW031). The
  approved `m6` phone mock showed one project; the maintainer replaced that rule. Open remote project tabs
  count too (HS2-RVQ2J5): their status rows and Stalled/Halted/Waiting callouts show beside local ones, named
  `<remote host> · <store name>` so equal names on two machines stay distinct, and the tokens/min gauge and
  tickets-updated count sum every open tab across servers. A store two remote tabs on one server share shows
  once. Closing a remote tab removes its rows. The away digest covers remote tabs the same way (§34.9,
  HS2-C5XSRH). Host warnings stay on this machine; the macOS screen saver page keeps local stores only
  (HS2-272CJB).
- **Devices:** request a Screen Wake Lock on phones and tablets, drift content slowly against OLED burn-in,
  and respect `prefers-reduced-motion`.
- **Requests:** standby issues no requests of its own; it renders the pushed live state model.

**As shipped.**

- **Settings.** `standby.enabled` (default on) and `standby.idle_minutes` (default 15, 1–1440) are
  machine-wide settings on the server's host. Clients read and write them with `GET`/`PUT
/standby-settings`. `hotsheet-cli settings set standby.<name> <value>` validates the value and
  always writes the global scope. In the app they are App Settings → General → Standby.
  A rejected save is announced once through the app toast and remains beside the controls
  through the recovery read. Read failures stay inline (HS2-Z10CYV).
- **Settings changes reach open clients (HS2-A5BTTK).** Every change pushes a cursored
  `standby_settings` change event (`store` empty; it carries no values). A `PUT /standby-settings`
  emits it itself; `hotsheet-cli settings set standby.*` announces its write to every running server
  on the machine with `POST /standby-settings/changed`, which emits the same event. Clients re-read
  `GET /standby-settings` on each new event (cursor-deduped across project streams, coalesced) and
  on change-stream resync, then re-arm the idle timer from the last activity with the new threshold.
  Nothing polls. A REST write on one server does not reach clients of another server process on the
  same machine until their next resync.
- **Idle entry.** Idle means no pointer, key, wheel, or touch input. One local timer counts it and
  never makes a request.
- **Moon button.** It sits directly before the left rail's collapse toggle. While the rail is
  collapsed, it moves with the toggle into the workspace toolbar.
- **Exit.** A click or tap anywhere on the display exits. Any key also exits, and the app beneath
  never receives that key.
- **Cursor.** The mouse cursor is hidden over the display as soon as it shows. Moving the pointer a
  little (more than 8 px from where it rested) shows it again, and it hides again after 3 seconds
  without movement; a nudge of a few pixels keeps it hidden, and moving never exits (HS2-1RGBCT).
  WebKit, including the macOS desktop app's WKWebView, repaints a CSS cursor change only when the
  pointer next moves, so `cursor: none` alone left the arrow showing after the Standby button's
  click and after every rest. The desktop app therefore also asks the shell to hide the cursor
  until the mouse moves (`desktop_hide_cursor_until_moves`, AppKit `setHiddenUntilMouseMoves:`) on
  entry and on each rest, and releases it on exit. A plain browser relies on the CSS rule; in Safari
  the cursor can stay visible until the pointer moves.
- **Scope.** Always every open project, entered from any tab or page (HS2-JGW031).
- **Freshness.** The freshness line reads the health of each project's change stream. A dropped
  stream turns the line amber ("connection lost · last update …") once it has stayed down past a
  20-second reconnect grace. A failed refresh after an event is not a dropped stream.
- **Layout.** Strip rows stay in name order, so a problem lights up in place and never moves.
- **Devices and motion.**
  - On touch devices, standby holds a Screen Wake Lock and takes it again when the page becomes
    visible.
  - The layout drifts a few pixels over 20 minutes, unless the user prefers reduced motion.
  - Portrait screens stack the gauge over the count.
  - Short landscape screens, 640 px tall or less (a laptop screen saver at 800x500), shrink the hero
    first and set each callout's title and detail on one line. Every callout, row, and the freshness
    line stays in view (HS2-D9F3CA).
- **Rendering.** The display is a manual-popover `<dialog>`. The top-layer watcher keeps it above
  every surface, including an open modal.

## 34.6 Project sidebar resources and Host Stats (HS2-NJE8DW)

The Project sidebar keeps its compact resource card while it waits for the selected host to report.
In that state the Pane owns Project content scrolling and its pinned header and footer dividers
(HS2-4F4EBG). A health snapshot, CPU sample, or hardware resource report enables a controlled Kerf
`PagedView` with **Project** and **Host Stats** pages. A stale report or a host's explicit unavailable
reading still enables both pages. The selected page is remembered per project and viewer and is
restored when that host reports again. The approved design is recorded on HS2-J1N15C, including its
final annotation: the host/update metadata shares the Resources header's left edge.

- **Project page:** the completion chart is a passive summary. A combined CPU, GPU, RAM, and AI
  resource card follows it. CPU and GPU are 0–100% gauges; RAM is a vertical level; AI is a real
  per-minute token trend and current tokens/min rate. Missing values read “N/A” in the compact four-column
  card and “Unavailable” on Host Stats and in the accessible metric names (HS2-7TCXXW). The compact
  gauges, plots and unavailable placeholders share one visualization height so the four values stay on
  the same baseline (HS2-M3BXRE). The AI rate is
  scaled with K, M, B and T suffixes at three significant digits (141075 reads “141K”), with its
  “tok/min” unit on its own line under the value; the accessible name keeps the exact rate (HS2-GM2JXQ).
  The AI trend is drawn on a continuous six-minute time axis that ends at the host gauges' tick, the sample
  time of the newest current CPU or hardware frame (HS2-RV6YTR), so the line slides left with every live
  frame (about every 2 s). Drawn history never changes shape; it only slides (HS2-0VQ60V, HS2-G3FYYM,
  HS2-2W0XBE). The server buckets fresh tokens by fixed 10-second wall-clock boundaries and sends the last
  eight minutes; a point sits on each boundary and counts the tokens of the 60 s that end there, read as
  tokens per minute. Only complete buckets are drawn: a boundary is drawn 2 s after it passes, so a snapshot
  still on its way cannot lower it, and the bucket still filling is not drawn, so the right edge never drops
  (the line ends at most about 12 s short of it). The boundary just beyond the left edge is kept and the line
  is cut along that fixed segment, so the left edge slides smoothly while old buckets are dropped. The
  vertical scale is the largest drawn value rounded up to a 1, 1.5, 2, 3, 5 or 7.5 step, so a small change in
  the peak does not rescale the line. From an older server without 10-second buckets, the same rules apply
  to whole minutes. The tick never comes from the render's own clock:
  a time that changed on every render made each unrelated render redraw the sidebar, which moved the phone
  list under an opening group menu. While no live frame is current, the graph shows the six whole minutes
  evenly spaced. The graph issues no request of its own and has no CSS transition; its accessible label
  still lists the six whole minutes, so it does not change on each tick.
  Ticket activity gauges are not resource gauges
  and no longer appear there (HS2-JS0ZQW). The Live line's chips start on the resource card's left border
  (HS2-CYA9RD). The Live line below it is **passive** (HS2-NJE8DW, maintainer
  decision): its compact chips and linked CI chips stay, the Needs-you and CI chips remain their own actions,
  and right-clicking the line still offers Clear CI Status, but there is no expand/collapse toggle and no
  expanded rows. Chips appear only when non-trivial; the queue runway chip was removed (HS2-5A83MR, TWD45K #6).
  Host callouts are not on the Project page; they head Host Stats.
- **Host Stats page:** opens with a **host header** (HS2-NJE8DW). The host name and quiet freshness line sit
  together as an inset heading group (HS2-H2P7Q9). "This computer" or "Remote server" identifies the host,
  followed by its report's real freshness (HS2-34KY0D):
  "updated just now" (newest sample under a minute old and current), "updated 3m ago", "not updating · last
  report 12m ago" once every sample is past its freshness cutoff or a feed fails, or "no report yet" before any
  timed sample, then each likely-critical
  callout (for example disk, §34.8) at full width, 8px apart (HS2-0EQMZZ). Resources, Storage and
  Network use the standard sidebar ListHeader size as level-two headings (HS2-JTN08X). Resources follows: the resource
  card at a roomier scale, whose CPU label names the logical core count of the per-core meter above
  it, "CPU (10 core)" (HS2-D2TY03), and whose RAM label names the host's total memory, "RAM (32 GB)"
  (HS2-NX41K9); the Project page's quarter-width card keeps "CPU" and "RAM". Then GPU device activity only when the host reports two or more GPUs; with
  one GPU, or none, the card's GPU gauge already says everything the list would (HS2-Y4ZTZ3). GPUs are
  named by model, falling back to "GPU n" only when the host reports none; a lone GPU's model is the
  gauge's hover title and part of its meter's accessible name, and a long model name in the devices
  card truncates with the full name as its title (HS2-AYR4RY). Two or more GPUs show as a two-column
  grid of cells, the maintainer's choice "Cells: dial over a horizontal VRAM bar, two per row" (HS2-5KN88Q).
  Each cell is the Resources usage dial. When any device has dedicated VRAM, every cell adds a VRAM
  line: a compact bar with "19 GB / 24 GB" for dedicated memory, "VRAM: Shared" for a GPU using system
  memory, or "VRAM: N/A" when the driver reports none, never an empty bar. Without any dedicated VRAM
  the grid shows dials only. Identical models are named once under the title ("2 × NVIDIA GeForce RTX
  4090") and the cells read "GPU 1"…"GPU n", with the model as their hover title. A failed reader's
  state shows under the title. The page then shows one storage card per
  included, present disk: the drive name on its own line, a compact usage bar with the free space beside
  it, vertically centered on the bar, and Read/Write rows of throughput and operations whose columns
  follow the card's own width, independent of the drive name; on a card too narrow for both, each
  operations rate moves under its throughput (HS2-V16J2X). Each throughput, operations and interface
  Down/Up value is at least as wide as its column's widest expected value, `888.8 MB/s` or `888.8 ops/s`,
  with tabular digits, so the columns hold still as values change; a wider value still shows whole
  (HS2-KJH8H0, `StableValue`). The Down and Up values of an interface row are always at least one column
  gap apart, whatever their lengths (HS2-NKXKVY). Network uses directional icons and fixed Interface/Down/Up columns;
  interfaces whose real RX and TX rates are both zero are omitted (HS2-36NG1C, HS2-CS9NXD,
  HS2-TB428B). Under the Network heading its box is titled "I/O" (HS2-7NM16H), and its down/up totals are
  centered on their own line under the title, above the interface table (HS2-1XG2G9). Each total holds
  the same `888.8 MB/s` minimum width, its text left-aligned beside its arrow, so neither the arrows nor
  the line move as the totals change (HS2-Y824Y2). Interfaces the
  total leaves out (tunnels and virtual links, see [host health](host-health.md#live-disk-network-and-gpu-activity))
  read in a quieter tone with "not counted in the total" on hover (HS2-R2DEM4). Each interface name
  follows a labeled icon for its best-guess type: Wi-Fi, Ethernet, cellular, VPN, virtual, or other
  (HS2-R5W6CP). Missing or stale values remain unavailable rather than becoming zero. Every I/O speed,
  here, in the sidebar and in migration progress, reads in MB/s or GB/s only (decimal, one decimal place):
  0.1 MB/s rather than 100 kB/s, and a nonzero rate under 0.05 MB/s reads "<0.1 MB/s" (HS2-NEJFE1).
- **Needs-you action (HS2-15TCAN).** In compact mode the Needs-you count is its own Kerf action
  `Chip` in the compact line: clicking it, or pressing Enter or Space on it, opens the
  ticket search across All Tickets with `is:waiting-on-you`, the Started tickets waiting on a
  feedback answer in the project's hosted Git stores. Explicit review requests without open feedback
  and tickets from other providers do not count. Its accessible name is "Show tickets waiting on you (N)".
  The expanded variant's Needs you row is not an action.
- **CI run link (HS2-P46CQ5, HS2-AS98S9).** In compact mode a CI chip whose run reports an http(s)
  page (`run_url`, for GitHub the Actions run) is a native Kerf link `Chip` (`href`, `external`):
  clicking it, or pressing Enter on it, opens that page in a new tab on the web, and the desktop shell
  sends the same new-window request to the system browser (HS2-0A7FWS). Its accessible name (`ariaLabel`)
  is the chip text followed by "open the <run> run", and Kerf adds "(opens in new tab)" (for example
  "CI · 1:05: open the main CI run (opens in new tab)"). It
  keeps its Clear CI Status target for the section's context menu. A run without a page, or with a page
  that is not http(s), keeps a passive badge.
- **Hover hints (HS2-AS98S9).** The Needs-you and CI chips carry their hover hint as Kerf `Chip`'s own
  native `title` (KF-AYF812); the interim app wrapper and its stylesheet are gone.
- **Disclosure retired (HS2-D1QK9S).** `ProjectLiveSection` has no compact/detail toggle. The
  `toggle-live-section` action, its handler, the persisted `liveSectionExpanded` workspace preference
  (ignored when an older record still has it) and the HS2-6NWFWH **Show live details** fallback label
  are removed. The expanded `m1` rows remain a static variant shown by the UX demo's Mode setting. The
  compact CI chip's display clock depends only on page and sidebar visibility.
- **Shipped (HS2-F788GW).** `ProjectLiveSection` renders the compact line and the expanded rows from the
  live state of the project's linked stores and the host health snapshot, both pushed and resynced on the
  change stream. Ages and decaying rates re-render from a local 30-second render clock that runs only while
  live state exists and never issues a request. The compact problem-state chip (May be stuck, Stalled,
  Halted) is a glyph whose title gives the state and the last-progress age of the stores that show that
  state, as do the expanded state row and the section's accessible name; a busier linked store never lends
  its age to a stalled one (HS2-PPZQX9). The grid sidebar's group titles pair their word the same way. CI (HS2-57BYEA) comes
  from the shown runs the project's stores list in their live `ci_runs` (HS2-M8HHEA, HS2-D3JJ49,
  [32](32-notifier-plugins.md) §32.8.5): a compact chip shows for each run that runs or waits to run
  (neutral), and for the newest run while it failed (danger), each titled with the branch, workflow when
  several differ, word, and short sha; the expanded section has one row per shown run (passed, failed,
  running, queued, cancelled) with its short sha and age. Glyphs match the Stats tile (HS2-E16ZEK).
- **Labelled CI chip (HS2-505PHC, shipped).** The compact CI chip keeps its status glyph as the Kerf
  `Badge` icon and adds text: `CI · 1:05` while the run runs, counted from the run's reported
  `started_at_ms` (`m:ss`, then `h:mm:ss` from an hour; a start ahead of this machine's clock reads
  `0:00`), `CI · running` before a start is reported, `CI · queued` while it waits, and `CI failed`. A
  running chip's title adds the elapsed time (`main CI running for 1:05 · 9f8e7d6`). The clock face moves
  each second from a second render-only display clock that runs only while the page and the project
  sidebar show, the section is compact, and one of its chips is running with a known
  start; it writes the same render clock and never issues a request. Queued and failed chips carry no
  clock. In compact mode the gauges, chips, Needs-you action and every visible CI run share one
  flow, side by side, and wrap onto a further line only when the sidebar is too narrow for the next
  pill (HS2-T1N4H8, replacing HS2-JR5ADM's line per run); a long CI chip still truncates. A change in
  the width of the clock or its label keeps the branch row and views in place unless it moves a pill
  across that wrap point.
- **Several CI runs (HS2-D3JJ49).** When several runs are in flight (several workflows, or several
  checkouts or branches), each gets its own chip, the same Kerf `Badge`, and its own expanded row; nothing
  is aggregated. A chip's face names what tells the runs apart: the workflow when their workflows differ
  (`CI · 1:05`, `Platforms · 3:10`), the branch before `CI` when their branches differ (`docs CI · queued`),
  each part cut at 16 characters with an ellipsis; one run reads `CI` as before. Beside other runs a row reads like its chip, without the branch or sha so it fits the narrow sidebar
  (`Platforms running`); a single run reads `main CI running · 9f8e7d6` as before. The
  server keeps the newest run per branch and workflow and lists at most 8.
- **Unverifiable CI runs (HS2-D3JJ49, replacing HS2-CC7TCB's `CI · unknown`).** A run that cannot be
  verified shows nothing: no chip, no row, and the Stats tile falls back to the newest run it can show or
  No CI reported. An active report without a confirmed provider observation is hidden immediately.
  A run the provider no longer knows or a restart re-check that settles nothing is also hidden
  ([32](32-notifier-plugins.md) §32.8.5). A run whose provider is only unreachable for now (a network or
  service error, a rate limit) keeps its chip if a watch previously confirmed the run; its title ends
  `provider unreachable, retrying`. The display clock stops once no chip ticks; it never issues a request.
- **Clear CI Status (HS2-7PSBHQ, HS2-D3JJ49, shipped).** Right-clicking a CI chip or row opens a Kerf
  `PopupMenu` context menu, as for the other sidebar entries, with **Clear CI Status** (Lucide `eraser`)
  for that run. Right-clicking elsewhere on the Live section, or pressing the context-menu key on its
  focused action chip, lists one item per shown run, each naming it (`Clear main Platforms Status`; a single run
  reads `Clear CI Status`). The app handles the context-menu key and Shift+F10 itself (HS2-VWB4KK). On a
  focused CI chip they offer that chip's run, and in every engine the menu opens below the focused control.
  WebKit sends no event for the key, and Chromium reports one at the control's middle. A right-click or
  Control-click that opens this menu selects no text: WebKit selected the chip's label behind the menu, so
  the press and the selection it starts are cancelled until the press ends or the menu opens (HS2-3AC8AS).
  A CI run without a
  page is a passive badge, so when the line shows one, a small **"…"** menu button (Kerf icon-only
  `PopupMenu`, Lucide `ellipsis`, named "Live Actions") follows the passive CI badges and lists the same
  Clear CI Status item for each shown run (HS2-CZ0NY7, maintainer choice; Kerf's "…" menu convention). It
  is a tab stop; Enter, Space or ArrowDown open it, and choosing an item or Escape returns focus to it. A
  line whose runs all have pages shows no "…" button. An item asks the project's server to forget that stored run
  (`DELETE /checkouts/{reference}/ci-status` with the run's `reported_at_ms`, `branch` and `workflow`, so
  a newer report is never cleared unseen); the pushed live state then removes its chip and row and leaves
  the others. Outside presses and Escape close the menu. With no CI run shown the browser's own menu stays.
- **Remote project tabs (HS2-4R99XY).** A cross-server tab shows the same gauges and chips, from the remote
  server's own live state. The browser's `remote:<binding>:<checkout>` id never equals the remote server's
  checkout id, and the remote server may host a store whose id the local server also uses, so each remote
  project owns a live store fed by its own change stream and its own `GET /live-state` resync, and the section
  reads the stores linked to the remote checkout id. A remote snapshot never enters the local store, so it
  cannot overwrite a local one, and closing the tab drops it.
- **Remote host warnings (HS2-K4DY5G).** The disk, memory, and other callouts describe the machine the project
  runs on, so a remote tab shows its own server's health and never this machine's. Each remote project owns a
  host-health resource read through its bridge path, fed by that tab's `host_health` events and resync; until
  it has read once the tab shows no callouts rather than the local ones. The local resource and the away
  digest's host rows keep reading this machine; standby's project rows, callouts and totals, and the away
  digest's project rows and tiles, include remote tabs (HS2-RVQ2J5, HS2-C5XSRH).
- **Server host gauges (HS2-EQFKM2).** Live shows CPU utilization and physical memory used on
  0–100% scales. Compact Live puts each reading next to its label and shows the host name for
  remote projects. The accessible region identifies the host in both modes. The fast CPU feed is
  scoped to the shown host and falls back to the slower health snapshot. This snapshot also supplies
  available and total memory, and recent CPU history for the expanded Live section. Unavailable and
  stale values appear in text. Gauge updates use the existing host-health events and long poll.
- **Workers badge (HS2-6B9S7P):** the live worker count is a badge on the **Workers** view button, hidden
  at 0. The button's title and accessible name carry the worker count and the time since last progress.
  The Workers button is a choice of the toolbar `SegmentedControl` view switcher, which Kerf prescribes
  for an exclusive view switch, so the `ToolbarButton` badge from `KF-HDQTVV` does not apply. The
  accessible name (`Workers View, 2 live`) and title (`2 workers live · last progress 2m ago`) shipped
  with HS2-6B9S7P. The blue decorative count uses Kerf’s public choice badge (KF-170258, HS2-FV0TC8).
  It caps the displayed count at `99+` and retains the exact count in the accessible name and title.

## 34.7 Workspace grid sidebar pages (HS2-E1AQE8, HS2-EZSQDF, HS2-0WVTWP, shipped)

**Status: shipped.** The shared group, the three group page bodies (HS2-E1AQE8,
`clients/web/src/components/terminal-operations-sidebar.tsx`, `grid-sidebar-*.tsx`,
`clients/web/src/grid-sidebar-live.ts`), and the Host Stats page (HS2-0WVTWP) page in production through Kerf `PagedView` (HS2-EZSQDF,
`clients/web/src/features/terminal-operations-surface.ts`), fed by the pushed live state.

The grid sidebar keeps today's completion charts and becomes swipeable pages. The maintainer chose these
pages (option A) over a single integrated line.

1. **Completion** (default, unchanged): `r3-grid-sidebar-page1`.
2. **Gauges:** `r4-grid-sidebar-page2-{light,dark}`. The same list header per group as page 1 (All
   projects, then each project) and the same divider under All projects. Each group's body is a pair of
   bare gauges (tokens/min, tickets updated/h) with the project's state glyph at the row end. When All
   projects shows (two or more open projects), each project's gauges read against the All projects scale
   (the sum of the open stores' 24-hour peaks) so their needles compare, and their titles name that
   scale; All projects and a lone project use their own (HS2-VFQM4D). The completion charts already
   share the All projects maximum (HS2-C9JM65).
3. **Triage:** `m2-grid-sidebar-projects`. One row per project with state glyph and state word, current
   ticket and phase, sorted by need, stopped-as-expected rows dimmed, durations on hover only (§34.4).
   The All projects group lists Needs you (only when non-zero) and workers live versus expected. Both count
   only the stores of loaded projects whose tabs are shown, each store once (HS2-0ZVS5W). Local and
   peer tabs read their own server's live state. The aggregate counts a stable store instance once
   across hosts and scopes a legacy store URL id to its host (HS2-23AEMM, HS2-0YFJ1C). Expected is each
   store's coordination worker plan when a dispatcher pool runs one, so a registered worker that never
   claimed reads as missing (HS2-BHPPAS); otherwise its distinct workers that held a claim in its current
   active period (§32.8.3), so finished workers still count.
4. **Host Stats (HS2-0WVTWP):** the Project sidebar's Host Stats page (`HostStatsPage`, §34.6), the same
   component with the same props: the selected project's host readings, the live summary (the Gauges
   readout's All projects summary, HS2-Y3E10H), host callouts, the remote-host flag, and AI allowances.
   The maintainer chose a fourth page over opening Host Stats from the Gauges readout. It is offered
   only while the Live activity feature is on (HS2-0F8V45) and the selected host has a report
   (`hasReport`), the Project sidebar's rule, so the pager has three dots until then. The selected
   host's CPU and hardware feeds run while Gauges or Host Stats is the chosen page.

Before a project's live state arrives, its gauges rest at zero without a glyph and its triage row
reads "No live state". Every body opens that project's statistics, as the completion chart does.

All pages share one group component (header, divider, and a per-page body slot), so project order,
alignment, and scroll position match across pages (HS2-E1AQE8).

**Minimized projects (HS2-RNW1YT):** open projects keep their groups in tab order (triage: by need).
Minimized projects follow under a final **Minimized Projects** Kerf `ListHeader` toggle with their
count, collapsed by default each session; expanding it shows their groups in the same order, and the
open state is shared by every page. All projects still counts every open project, minimized ones
included. The grouping is the one `partitionMinimizedProjects` definition in
`clients/web/src/project-minimization.ts` that the rail switcher's Minimized Projects submenu uses
(HS2-2609BW). The maintainer's review asked for minimized projects to be reachable behind a final
item "rather than listing them all right away", so the sidebar uses a collapsed section, not a
plain heading.

**Paging (HS2-EZSQDF):** swipe, horizontal trackpad scroll, dot click, and arrow keys change pages. The page
dots float **fixed at the bottom of the sidebar** above scrolling content (approved with
`r3-grid-sidebar-page1`). The selected page persists per viewer; Completion is the default. Paging uses
Kerf `PagedView` (`KF-0QJ2K3`), which jumps without animation under `prefers-reduced-motion`.

The page is stored in the viewer's `localStorage` (`hotsheet.terminals.sidebar-page`); an unknown or
unreadable value shows Completion. A stored Host Stats page shows Completion while Host Stats is not offered
and keeps the stored choice, so Host Stats returns once the host reports (HS2-0WVTWP). Each page scrolls on its own beneath the dots. Gauge rates decay
with time, so a local minute clock re-renders them while any store reports live state; it never
issues a request. A store linked by several open projects counts once in All projects. The completion
page's All projects group follows the same rule (HS2-AZX4H6). Projects whose tabs report the
same set of live stores, such as a local tab and a remote-host tab of one project, add their
completed-today, in-progress and trend values once. A store is identified by its stable instance id
(`hotsheet-store.json` `instanceId`, sent as the live state's `instance_id`), which every clone of a
Git store shares, so one store hosted by two machines also counts once; legacy metadata without an
instance id falls back to the hosting server's store id (HS2-23AEMM). When the server reports each
source's share of the counts, All projects adds every source once, so projects that share only some
of their sources count the shared ones once (HS2-AP1ZCS). A project from an older server without
those shares, or without live store information, still counts on its own.

The Gauges page also shows the server hosting the selected project (HS2-EQFKM2) with the Project
page's compact CPU, GPU, RAM, and AI resource card (§34.6), the same `HostResourceSummary` component
fed the same host readings (HS2-Y3E10H). Its AI usage covers the same stores as All projects, each
store counted once; with one project open those are that project's stores. The card sits above the
project activity groups, which continue to show per-project and All Projects work metrics. It shows
no host name, CPU trend, or per-disk and per-interface rows; that detail belongs to Host Stats
(the grid sidebar's Host Stats page, HS2-0WVTWP). Each metric owns an equal column with its value centered
under its dial or graph, so a reading changing length (8% → 88% → 100%) moves no column (HS2-JEFJAC).

The Project sidebar's Host Stats Resources card shows per-core
busy percentages when the selected host supplies a fresh frame (HS2-H6CKF2, HS2-4X4GH8). On Host
Stats the per-core meter (or the history fallback) leads the Resources card at its full content width,
above the CPU and GPU percentages (HS2-MKCJZN). Both keep the
aggregate CPU reading visible and use recent history when per-core values are unavailable. The
Project page keeps its compact aggregate CPU glance. While a newly selected host's live CPU feed has
not delivered its first live frame (a project switch, especially to a remote project), Host Stats holds
the per-core meter's place instead of showing the history chart for a moment (HS2-A7E4H1): the meter
draws unlit, named "N cores: waiting for a reading", in the layout the starting frame names or the one
this sidebar last saw for that machine (local projects share one; a remote machine is its reviewed
binding), and before any layout is known a meter-height skeleton stands in. A feed that is
unsupported, unavailable, failed or stale still falls back to history.

The same selected host supplies disk read and write throughput, network RX and TX throughput, and
GPU activity when its platform exposes those measurements (HS2-YQBEC0, HS2-Y85WKB, HS2-TZBFQN).
The Project resource card shows the measured GPU host total when available. Host Stats shows
individual devices, with disk operation rates when reported. Host Stats identifies
hardware that is warming up, unavailable, or unsupported. It keeps known disk capacity and measured
GPU device readings even when the host cannot report aggregate activity (HS2-GJZWAB). See
[live hardware readings](host-health.md#live-disk-network-and-gpu-activity) for the sampling and aggregation rules.

## 34.8 Stats Right now (HS2-ERTNJ7, HS2-NS0AYR, HS2-9AN4DN shipped; HS2-DTAVQA partial)

A **Right now** section above the existing "Ticket flow and usage" on the Stats page, approved as
`m3-stats-right-now-{light,dark}`. Scope follows §34.3.

- **Tiles (HS2-ERTNJ7):** full tokens/min gauge; tickets updated in the last 60 minutes with a sparkline;
  completed since a period start; Needs you (tinted when non-zero); workers live versus expected; `main` CI.
- **Projects table (HS2-ERTNJ7):** state glyph and word, project, current work (ticket and phase, including
  final-testing tickets waiting on CI), last progress, ETA overrun, a 12-hour token sparkline (the queue runway column was removed by
  HS2-5A83MR),
  and the one action that unsticks it (Open terminal, Answer). Sorted by need, with a "data as of"
  freshness line.
- **Shipped (HS2-ERTNJ7).** `StatsRightNow` and `StatsProjectsTable` render from the pushed live
  state; a 30-second local display clock ages values only while Stats is shown and never requests.
  Visible local Stats follows the host channel's latest live state for the open stores in scope
  (HS2-5K3XFW). Hiding Stats or the browser stops that interest. Returning receives the current
  snapshots, and legacy hosts still update through the project change stream.
  "Data as of" is when the client last applied a snapshot. Completed counts today's UTC calendar day
  from the analytics the page already loads, labelled with that midnight's local time. The `main` CI tile
  (HS2-E16ZEK) renders the newest shown run any store in scope lists (HS2-M8HHEA, HS2-D3JJ49,
  [32](32-notifier-plugins.md) §32.8.5; a run that cannot be verified is skipped): a status word and glyph (Passed, Failed, Running, Queued,
  Cancelled), the branch and short sha, the age of `finished_at_ms` (or how long it has run or waited)
  from the local display clock, and a View run link when `run_url` is set. Only a failure tints it. With
  no reported run it says No CI reported. It makes no request. The Tokens 12h column draws
  a `GlanceSparkline` of the snapshot's 12 hourly token buckets (HS2-TRZGT3), aligned to the display
  clock, with the current tokens/min beside it.
- **Overnight timeline (HS2-9AN4DN):** one swimlane per project over a selectable window (default: since
  standby was entered, or the last 12 hours), segments coloured by state (Active, Waiting on CI, May be
  stuck, Waiting on you, Stopped, Stalled, Halted), and a tick per completed ticket. Hover shows state,
  start, end, and duration. It needs persisted per-store state transitions: compact append-only records
  with bounded retention, served over REST with CLI parity.
- **Shipped (HS2-9AN4DN).**
  - **Record format.** Each time a store's published live state changes its timeline state, the server
    appends one line `{"v":1,"at_ms":…,"state":…}` to the store's machine-local, gitignored
    `metrics/local/live-history.jsonl` (`hotsheet_ticketing::live_history`).
    - **Waiting on CI follows the claim phase (HS2-M8V47M).** The server and the client's open segment use
      `waiting_on_ci` for an active store with at least one live claim when every live claim is in
      `final_testing`. Other snapshots use their live word. This describes the work's reported phase.
    - Keep the CI tile independent of the timeline state. The shown runs (HS2-M8HHEA, HS2-D3JJ49) come
      from the store's linked checkouts. A queued or running report can belong to another checkout's
      workflow, and the run relevant to a claim can be missing or superseded in the summary.
      A change to run-based history requires [ticket-specific gate evidence](29-affected-local-verification.md)
      that identifies the claim's required commit and the run covering it under the project's development strategy.
    - An unchanged state writes nothing. A time before the last record is clamped to it.
    - Past 4096 records, the next append rewrites the file. It drops records older than 7 days but
      keeps the newest older one, so a window's opening state stays known.
    - Readers skip torn lines and unknown versions.
  - **REST.** `GET /live-history?since_ms&until_ms` replays every hosted store's records into
    segments clipped to the window, merging equal neighbours. Time before the first record is left
    empty. It also adds the completion ticks inside the window, taken from each ticket's own history.
    The default window is the last 12 hours, clipped to now and to the retention.
  - **CLI.** `hotsheet-cli live-history [--hours N]` prints the same lane for the selected store
    straight from its files, with no server.
  - **Card.** The card sits under Right now, above This Mac.
    - The window select offers Since Standby (once standby was entered in this session while the
      Standby feature is on, and then the default; HS2-951155), Last 12 Hours (otherwise the
      default), and Last 24 Hours.
    - The history is read when Stats opens, when the window changes, and on a change-stream resync.
      Pushed snapshots extend the last segment between reads; the display clock never requests.
    - Lanes are in name order. Each segment's and tick's title gives the state or ticket, start, end,
      and duration. The legend lists the states, and shows Stalled and Halted only when a lane has them.
- **This Mac cards (HS2-NS0AYR):** disk free with rate, time to full, and the largest growing directory
  when known; memory pressure with swap trend; CPU with a sparkline and top process (a long process name
  stays on one line, ellipsized in the middle so its CPU share shows, with the full line as its title,
  HS2-2TEAFA); power and sleep (kept
  awake or at risk); network and thermal only when degraded. Cards past a threshold take the warning tone.
  The group is labelled with the server's host name, because the viewer may be remote.
  Visible Stats receives the current snapshot from the local host channel (HS2-5K3XFW). Hiding Stats
  releases the subscription. Older peers and interrupted connections retain the event-driven refresh.
- **Shipped (HS2-NS0AYR).** `StatsThisMac` sits below the Projects table and above Ticket flow and
  usage, headed by the host name with "Server host · platform · sampled time". Disk, memory, CPU,
  and power always show; network and thermal only while warning or critical. Crossed cards take
  the warning or danger tone; `unsupported` and `unavailable` signals say so and show no value. The
  runtime creates one host-health resource fed by every project stream's `host_health` events and
  resyncs. The CPU card draws a `GlanceSparkline` of the snapshot's last hour of five-minute
  averages on a fixed 0 to 100 scale, from the first sampled bucket (HS2-RBFR94; `docs/host-health.md`).
  While Stats shows, the CPU card follows the live CPU feed (HS2-CPFBWP): the busy percent every two
  seconds, the core count, and a per-core LED meter (`CpuCoreMeter`), long-polled only while Stats is
  visible. Each other monitored, connected disk gets its own Disk card after the store's, and a newly
  detected disk asks once in a Kerf `StateBanner` whether host health should watch it (Monitor or Ignore;
  HS2-NHK8V8). The banner uses the stacked copy layout, so its detail wraps and a phone shows the whole
  question (HS2-4JRM43).
  The store's Disk card names the largest growing Hot Sheet-managed directory, such as "Grew most:
  worktrees/hs2-x +12 GB in 1h 00m" (HS2-KK02QB). The server measures it hourly, and again when a
  This Mac card opens on a result older than 15 minutes, within a two-second walk budget. A walk
  that runs out of budget says "partial walk", and the line reads "No growth measured yet" until
  two walks can be compared. The name appears only in the snapshot, never in events or logs
  (`docs/host-health.md`, "Largest growing directory"). The left column beside the cards is
  reserved for the Overnight timeline.
- **Remote project Stats (HS2-0TRWE1, shipped).** Stats scoped to a remote project tab shows that
  tab's own server, never this machine. `clients/web/src/stats-hosts.ts` picks the machine: the
  remote tab's server, else this one. The same `StatsThisMac` renders it:
  - The header is the remote's host name with "Paired Remote · platform · sampled time", the name
    Systems uses for the same machine.
  - The data is the tab's own host-health resource (HS2-K4DY5G), fed by its change stream. While
    Stats shows on a visible page it also follows the remote's `host_health_snapshot` topic through
    the tab's bridge path; the realtime channel owns reconnect backoff. Nothing reads on a timer.
  - Until the remote has answered, the section reads "Loading <remote host> Health". A failed first
    read reads "<remote host> health is unavailable." with the reason; a failed later read keeps the
    last snapshot under the stale banner. This machine's numbers never stand in.
  - The CPU card follows the remote's live CPU feed through the tab's path, as the sidebar gauge does.
  - A disk choice saves on this app's own server, so a newly detected remote disk is named without
    Monitor or Ignore, and says the choice is made in Hot Sheet on that machine.
  - The data is the same `GET /host-health` / `host_health_snapshot` contract the remote tab's sidebar
    and Systems already read through the remote session, so the remote's authorization decides what
    the section shows.
  - Selecting a local tab shows this machine again.
- **Cross-project Stats per server (HS2-2396Q3, shipped).** All-projects Stats shows this server's
  section first, then one section per remote server with at least one open tab, ordered by host name
  (then binding id). Sections are grouped by binding: two open tabs on one server give one section,
  read through its first open tab. Opening a server's first tab adds its section, and closing its
  last tab removes it.
  - Each remote section uses the same remote form, resource and visible-only snapshot follow as
    remote project Stats. Only this server's section follows the live CPU feed; a remote section's CPU
    card shows its snapshot and sparkline, so the summary page adds no two-second feed per server.
  - An unreachable server keeps its section and says so: loading, unavailable with the reason, or
    the stale banner over its last snapshot. It is never omitted, so a down server stays visible.
  - The sections stack in the Stats content flow between the Overnight card and Ticket flow and
    usage. Many servers add sections down the page; there is no separate layout.
- **Host health sampler (HS2-DTAVQA):** a server-side sampler of those signals pushes threshold crossings
  and coarse snapshots over the existing WebSocket; sampling cadence is server-local and clients never
  poll. Thresholds are configurable with CLI and REST parity, and use hysteresis so they do not flap. macOS
  is first; other platforms report unsupported signals explicitly. The sampler also feeds the sidebar
  callouts (§34.6) and the away digest.

## 34.9 While-you-were-away digest (HS2-JJ9RYN, shipped)

Shown on leaving standby, approved as `m7-away-digest-light`, composed with Kerf's dialog component.

- The time range and duration spent in standby.
- Three tiles: Completed, Need you (tinted when non-zero), and tokens with cost.
- One row per event since standby began, each with the single action that resolves it: a project stalled
  (Open), waited on you (Answer), paused at a usage limit with its resume time, a host threshold crossed
  (for example a disk dip), a queue finished.
- Actions: Dismiss and "Show what needs me".
- An uneventful standby exits silently, with no digest.
- Sources: the live state transitions (HS2-JTTQMY), host health events (HS2-DTAVQA), and the activity
  narration digest ([15-activity-narration-interface.md](15-activity-narration-interface.md)) where useful.

**As shipped (HS2-JJ9RYN).**

- **Recording.** While standby shows, the standby controller diffs each pushed live-state snapshot and
  host-health snapshot it already receives (`clients/web/src/away-digest.ts`). It issues no request.
  It notes:
  - a newly stalled claim (Open);
  - a ticket that newly waits on you (Answer);
  - a usage-limit pause, with its reset time, or how long it lasted once it cleared;
  - a host signal that rose to warning or critical, with free disk, battery, or CPU busy where known;
  - a store that went Active to Stopped, every claim released ("finished its run", with the number of
    tickets claimed during that run). The live state no longer carries queue runway (HS2-5A83MR), so the
    row does not say whether Up Next still holds ready work.
    A store first seen during standby counts from its first snapshot. The activity narration digest is
    not used: these rows already cover what it would add.
- **Tiles.**
  - Completed counts the completion events inside the standby window, deduplicated across projects
    that share a store. It comes from each open project's `GET /checkouts/{id}/confidence-report`,
    read once when standby exits; a failed read counts none.
  - Need you is the waiting count at the moment standby exits.
  - Tokens is each open project's stores' recorded fresh tokens (cache reads excluded, HS2-ZBP3G1) across the whole window, read once when
    standby exits from `GET /stores/{id}/live-tokens?since_ms&until_ms` (HS2-ZTRF4Q). Before that
    read, a gap of more than the pushed snapshot's 5-minute series between snapshots read as 0. The
    tile never shows fewer than the distinct per-minute buckets the snapshots carried. When any store's
    read fails, or the window starts before the server's two-day retention, it falls back to those
    buckets; with none it shows "—" (unknown) rather than 0. The same read returns `cost_usd`, the
    recorded cost of that usage (events are priced when recorded, `docs/14` §14.2), and
    `unpriced_tokens`, the tokens recorded without a cost because their model has no price
    (HS2-9V4CGN). The tile reads `Tokens · $6.20` when every store reported a cost and priced all its
    usage, and the window read's tokens are the ones shown; otherwise it shows tokens alone (an
    unpriced model, an older server, or the snapshot fallback).
- **Remote project tabs (HS2-C5XSRH).** The digest covers every open tab, as standby does (§34.5).
  A remote tab's stores are recorded under their binding-qualified keys and named
  `<remote host> · <store name>`, so their stalled, waiting, usage-limit and finished-run rows, Need
  you, and the snapshot token fallback count beside local ones. The window token read for a remote
  store goes through that tab's bridge path with the remote server's native store id, one read per
  store; a key that belongs to another binding is never sent. Completions already read every open
  tab. Open and Answer on a remote row open the ticket in that remote tab: the row's project id is
  passed beside the slug, because a `remote:<binding>:<checkout>` id is not valid `@project/` link text.
  Host rows stay this machine's.
- **Silent exit.** The digest shows only when some row, completion, or token was recorded; otherwise
  standby exits silently. Re-entering standby while the exit's completions load drops that digest.
- **Dialog.** Kerf `DialogSurface`, named "While you were away" and described by the time range. Need
  you takes the warning appearance while non-zero, as on Stats. Rows are oldest first, each with its
  Lucide glyph from `live-state-icons.ts`. Open and Answer open the ticket in its project through the
  linked-ticket search. "Show What Needs Me" (the mock's "Show what needs me" in Kerf's title-case button style) opens cross-project Stats and appears only while
  something needs you. Dismiss, the close button, and Escape close it.

## 34.10 Icons and Kerf gaps

**State icons (HS2-CSPKQX).** Glyphs are official Lucide assets through the shared icon component. The
maintainer standardized this set on 2026-11-06 (May be stuck chosen over `clock-alert` and `timer-off`; the
rest kept as in the approved mocks). Every glance surface takes them from
`clients/web/src/live-state-icons.ts`, pinned by `live-state-icons.test.ts`.

| State                | Lucide icon     |
| -------------------- | --------------- |
| Standby button       | `moon`          |
| Active               | `activity`      |
| Waiting on you       | `hand`          |
| May be stuck         | `hourglass`     |
| Stalled              | `octagon-alert` |
| Halted / usage limit | `zap-off`       |
| Stopped              | `circle-pause`  |

**Kerf capabilities.** Both gaps filed for these surfaces shipped in Kerf 5.0.0-beta.124, adopted by
HS2-GAJSX9:

- `KF-0QJ2K3`: PagedView, swipeable panes with bottom-floating page dots (HS2-EZSQDF). A styled
  `wa-carousel` is not a substitute; it also sits behind the Web Awesome license decision.
- `KF-HDQTVV`: a count badge on `ToolbarControlGroup` buttons. `KF-170258` adds the same public badge
  to a `SegmentedControl` choice and HS2-FV0TC8 uses it on Workers. `KF-WP2BJJ` (Kerf beta.161) adds
  `badgePalette`, a paired fill and text color; HS2-ZV6P0D moves the Notifications count onto it with
  the up-next fill and its dark text, so its paint is unchanged in both schemes. The Settings
  pairing count is the last use of the hand-positioned count styling; HS2-H4SNMW moves it and
  deletes that styling.

## 34.11 Ticket map

| Requirement                                                   | Section    | Ticket     | Depends on              |
| ------------------------------------------------------------- | ---------- | ---------- | ----------------------- |
| This requirements document                                    | all        | HS2-3AA1N7 | none                    |
| Per-project live state model, rates, 24-hour peaks, push      | §34.2–34.3 | HS2-JTTQMY | none                    |
| Live state kept across restarts, minute rebuild and decay     | §34.3      | HS2-MHW3SX | HS2-JTTQMY              |
| Glance gauge, full and bare variants                          | §34.3      | HS2-CVE3SK | none                    |
| Standby mode                                                  | §34.5      | HS2-EQVZTZ | HS2-JTTQMY, HS2-CVE3SK  |
| Standby settings pushed to running clients                    | §34.5      | HS2-A5BTTK | HS2-EQVZTZ              |
| Project sidebar Live section                                  | §34.6      | HS2-F788GW | HS2-JTTQMY, HS2-CVE3SK  |
| Server host CPU and memory sidebar gauges                     | §34.6–34.7 | HS2-EQFKM2 | HS2-DTAVQA, HS2-CPFBWP  |
| Grid Gauges compact host resource card                        | §34.7      | HS2-Y3E10H | HS2-NJE8DW              |
| Workers view button badge                                     | §34.6      | HS2-6B9S7P | HS2-JTTQMY, `KF-170258` |
| Grid sidebar shared groups, gauge and triage page bodies      | §34.7      | HS2-E1AQE8 | HS2-JTTQMY, HS2-CVE3SK  |
| Grid sidebar paging with floating dots                        | §34.7      | HS2-EZSQDF | HS2-E1AQE8, `KF-0QJ2K3` |
| Grid sidebar Host Stats page                                  | §34.7      | HS2-0WVTWP | HS2-NJE8DW, HS2-Y3E10H  |
| Stats Right now tiles and projects table                      | §34.8      | HS2-ERTNJ7 | HS2-JTTQMY, HS2-CVE3SK  |
| Host health sampler and push channel                          | §34.8      | HS2-DTAVQA | none                    |
| Stats This Mac cards                                          | §34.8      | HS2-NS0AYR | HS2-DTAVQA, HS2-ERTNJ7  |
| Stats overnight timeline with persisted transitions (shipped) | §34.8      | HS2-9AN4DN | HS2-JTTQMY, HS2-ERTNJ7  |
| While-you-were-away digest (shipped)                          | §34.9      | HS2-JJ9RYN | HS2-EQVZTZ, HS2-JTTQMY  |
| Stuck causes: usage-limit resume time, awaiting input         | §34.2      | HS2-EGKKA0 | HS2-JTTQMY              |
| Standardize the state icons                                   | §34.10     | HS2-CSPKQX | none                    |
| macOS screen saver                                            | §34.12     | HS2-MZM988 | HS2-EQVZTZ              |
| Speedometer gauge request (intake)                            | §34.3      | HS2-PZPD83 | covered by HS2-CVE3SK   |

## 34.12 macOS screen saver (HS2-MZM988)

A real macOS screen saver, `HotSheet.saver`, so that macOS asks for the account password when the saver ends.
That prompt is the system setting "Require password after screen saver begins"; an app cannot turn it on
without a device-management profile, so Hot Sheet reports the setting's state and the System Settings path
(`hotsheet-cli screensaver status`) rather than changing it. The visual is the standby screen itself.

- **One implementation.** `StandbyScreen` already has an `inline` presentation and is a pure render of a
  model. The saver's page (`clients/web/src/standby-saver/`) mounts that component and derives the model with
  `standbyModel` from the same live state list the app uses, so the saver cannot drift from standby. It is
  built by `npm run build:saver` into one classic script and one stylesheet, because WebKit refuses module
  scripts over `file://`.
- **Native host.** `clients/macos-screensaver/` holds a `ScreenSaverView` subclass that renders the page in
  `WKWebView` and presents the resulting image through a native view (universal binary, macOS 12 and
  later, ad hoc signed locally; `build.sh`). The sandboxed `legacyScreenSaver` engine can attach the view
  before it calls animation startup. Either starts delivery once, and stop or detach ends it. The host
  buffers messages through page readiness and limits page recovery attempts. It replaces a failed
  renderer without waiting for a capture callback from the removed view (HS2-5MV3PJ).
- **No secret, no network.** The saver holds no server credential and opens no connection. The Hot Sheet
  server leaves one JSON snapshot in the engine's container
  (`~/Library/Containers/com.apple.ScreenSaver.Engine.legacyScreenSaver/Data/Library/Application Support/HotSheet/standby-snapshot.json`),
  written atomically by rename. The saver watches that directory and reads the file when it changes.
  While attached, it coalesces native image updates after data changes, resizes and local clock and
  freshness ticks. It keeps one capture in flight.
- **Snapshot.** `{version: 1, written_at_ms, valid_until_ms, live}` where `live` is the `GET /live-state`
  list. The saver ignores a file that is not valid JSON, and the page ignores JSON that is not a snapshot, so a
  half-written or foreign file leaves the last good display. `valid_until_ms` is how long the server vouches for
  the file: a running server rewrites it before then, so once it passes the freshness line says "connection
  lost" and a stopped Hot Sheet never looks healthy.
- **Server.** The notification router already sees every `live_state` event and ticks once a minute. On each
  it calls `standby_saver::write`, which mirrors the last pushed snapshots (`live_state::current_all`, read
  only: it rebuilds nothing and pushes no event) into the snapshot file. That adds no timer, and it writes only
  where a snapshot folder exists, so a machine that never installed the saver gets no file and no work. The
  minute write keeps `valid_until_ms` three minutes ahead of the clock while the server runs.
- **Install and status (headless).** `hotsheet-cli screensaver install [--bundle <HotSheet.saver>]` copies the
  bundle into `~/Library/Screen Savers` (a newer build replaces the old one whole; re-running is safe) and, when
  the engine's container already exists, creates the snapshot folder that opts the server in. `status` reports
  whether it is installed, whether a snapshot waits, and whether macOS asks for the password after the saver
  (read from `sysadminctl -screenLock status`; anything unreadable is "unknown", never a guess), with the exact
  System Settings path for each step still to do. `uninstall` removes the bundle and the folder. Without
  `--bundle` the CLI looks in the desktop app's resources, then in a development build.
- **Test isolation.** `HOTSHEET_SCREENSAVER_HOME` replaces `$HOME` for these locations; `.cargo/config.toml`
  forces it to a repository-local folder so no test touches the real container or `~/Library/Screen Savers`.
  That folder is shared by every test process, so a test that asserts the server's own snapshot gives its
  server a private saver home (`AppState::with_screensaver_home`); otherwise concurrent test servers overwrite
  each other's snapshot (HS2-MC2PSC). Such a test waits for the write on the server's own count of finished
  snapshot writes (`AppState::screensaver_writes`), not on file events: under heavy file churn `fseventsd`
  took minutes to start a watch or reported a write after the test's deadline (HS2-VZ194K).
- **Content.** The same as standby: project names and states are visible while the screen is locked. A
  counts-only mode is HS2-R7CXD5.
- **Verification.** `clients/macos-screensaver/check.sh --headless` builds and checks the signed universal
  bundle, exercises capture scheduling with synthetic inputs and compiles the hosted harness. Without
  `--headless` the harness loads the bundle in a window and checks attachment before animation, nonzero
  startup, rename delivery, idle expiry, recovery, invalid snapshots and resizing. The separate real
  engine checklist is HS2-P01KTG. Signing for distribution is HS2-XB5EME. Running the check in the macOS
  job is HS2-CWP7G0.
