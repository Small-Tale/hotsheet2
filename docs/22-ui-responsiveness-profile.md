# Browser UI responsiveness profile

This profile records why the web client can feel slow when several projects and
terminal or AI sessions are open. It is an investigation baseline for
`HS2-WDTN3W`; implementation work belongs to its linked follow-up tickets.

## Reproduce the trace

From `clients/web`, run `npm run profile:ui`. The opt-in Playwright scenario
opens two projects, keeps a 138-ticket main project warm, exposes 12 terminal
sessions, and exercises three switches in each direction before search, a
ticket update, terminal opening, AI chat creation, a sustained AI output
stream, and switches with activity present. It runs at 1440 × 900 and
760 × 900. The real application UI and state logic run in Chromium; HTTP,
WebSocket, and terminal data are deterministic, contract-shaped fixtures.
Run `npm run profile:pty` from the same directory for the `HS2-K7FJVK`
load scenario described below.
Run `npm run profile:pty:real` for the isolated local-server and OS PTY
scenario described below.
The 200-ticket real Git/server board test remains available through
`npm run test:real-world-performance` for storage and transport timing.

The run writes Chrome DevTools traces and interaction windows under
`clients/web/target/performance-traces/`. Run
`node scripts/summarize-ui-trace.mjs target/performance-traces/<trace>.json`
from `clients/web` to extract marked windows, renderer-main task time,
JavaScript calls, style update, layout, and paint. The raw JSON can also be
opened in Chrome's Performance panel. The summary categories are inclusive
event durations and should not be added together. The action windows include
Playwright dispatch and two frames, so compare renderer work and the app's
`hotsheet:interaction-timing` click-to-paint measurements rather than
treating their wall duration as user input latency.

These are development-build traces with tracing overhead on one machine.
Repeat on the same build and machine before comparing a change; use the
interaction timing events and a production build for final user-facing
latency targets. The synthetic transport keeps this profile focused on the
browser main thread and cannot establish live server, network, or disk
latency. The default `profile:ui` terminal data describes session presence;
`profile:pty` adds a binary WebSocket output stream.

## PTY output with concurrent workspace activity

`npm run profile:pty` keeps the same two projects, 138-ticket main board,
12 terminal sessions, search/update flow, and AI chat. With a terminal
viewport visible, it sends 600 binary PTY frames (1,161,600 bytes) and
30 concurrent AI events while searching, updating Up Next, and switching
projects at 1440 × 900 and 760 × 900. It writes separate
`hs2-k7fjvk-<viewport>-chromium-trace.json` and
`hs2-k7fjvk-<viewport>-interaction-windows.json` files in the trace
directory above. Run the same trace summarizer for the `pty-load` and
`pty-*` windows. The three pre-load switches in each direction provide a
same-run idle comparison.

| Single Chromium run                           |    Desktop |     Narrow |
| --------------------------------------------- | ---------: | ---------: |
| Idle switch to one-ticket project, three runs | 136–186 ms | 162–205 ms |
| Switch to one-ticket project during PTY load  |   1,518 ms |     200 ms |
| First PTY paint upper bound                   |     232 ms |      85 ms |
| Input-to-WebSocket-route upper bound          |       2 ms |      23 ms |
| Input echo paint upper bound                  |      79 ms |      96 ms |
| PTY send API time, 600 calls summed           |     137 ms |     142 ms |
| Frame gaps over 50 ms during load             |         15 |          6 |
| Longest main-thread task during load          |     562 ms |     125 ms |
| Garbage-collected retained JS heap delta      |   +1.76 MB |   +1.75 MB |

The desktop load window accumulated 1,522 ms of style updates, and its
project switch to the small project accumulated 1,134 ms. The same switch
had a 562 ms main-thread task. The narrow switch remained near its idle
range, but uses a dispatched change event while the expanded terminal
drawer covers the project picker. Its wall time therefore cannot be used
as a pointer-interaction comparison with desktop. `HS2-DM2SK3` tracks the
desktop project-switch bottleneck.

The PTY route sends the same binary frame shape as the terminal WebSocket
but has no OS PTY, server attach, or real network. The recorded
`networkTransportMs` is therefore `null`; `messageSendApiMs` sums the
600 synchronous fixture send calls, and the first-paint and echo numbers
include screenshot polling and Playwright scheduling. The narrow drawer
covers workspace controls, so the load scenario dispatches their DOM
click/change events while keeping the PTY viewport open. This exercises
application state and rendering under load, but those narrow action wall
times omit physical pointer targeting. Frame gaps come from
`requestAnimationFrame`; a gap over 50 ms is a coarse dropped-frame
signal, not a complete frame-by-frame presentation trace. The heap delta
compares `Runtime.getHeapUsage` after garbage collection before and after
the burst; it is a single-run retained-heap observation, not a leak rate.
These development-build traces include CDP tracing overhead. Repeat on
the same build and machine before drawing a performance conclusion.
The real local-server profile below measures transport and echo outside
the fixture.

### Project switching during PTY output

`HS2-DM2SK3` parks the outgoing project's keep-alive terminal viewports
before the selected project changes. In the same synthetic profile, the
desktop switch from the 138-ticket project to the small project fell from
1,786 ms to 266 and 297 ms in two runs. The reverse switch fell from
630 ms to 417 and 433 ms. The first after trace reduced desktop switch
renderer task time from 1,758 to 232 ms, style updates from 1,384 to
70 ms, and its longest task from 819 to 98 ms. A second after trace found
271 ms renderer task time, 76 ms style work, and a 102 ms longest task.
Narrow switch windows stayed near their prior 204 and 335 ms.

The PTY burst as a whole can still drop frames; this change bounds the
project transition under that load. The before/after interaction windows,
wide/narrow traces, and live-terminal return screenshots are attached to
`HS2-DM2SK3`. Trace categories are inclusive and should not be summed.

### Grid mode and full-screen switches

`clients/web/tests/terminal-grid-reuse.spec.ts` walks six mounted terminals
from a project's drawer grid into the workspace grid, into and out of full
screen, and back, timing each step until all six previews are settled with
their output. Before `HS2-AMNNBR`/`HS2-TBQQ00` every step disposed and
recreated all six emulators and sockets (503, 364, 374, and 750 ms with
instant fake sockets; a real PTY adds attach and scrollback replay per
terminal). After, no step creates an emulator or socket (208, 160, 168, and
220 ms, mostly Playwright polling), and the spec fails if one is recreated.

## Real local-server PTY transport

`npm run profile:pty:real` builds the local CLI and server binaries, starts
an isolated store and server for each viewport, and mounts the shipped
terminal viewport on its real terminal attach socket. An unbuffered Python
PTY process writes 600 timestamped output blocks with terminal line breaks.
The browser records binary WebSocket arrivals and bytes, input echo, frame
gaps, long tasks, garbage-collected heap, and a DevTools trace at 1440 × 900
and 390 × 844. The command writes
`target/performance-traces/hs2-e035f5-<viewport>-metrics.json` and
`-chromium-trace.json` under `clients/web`. It is opt-in because it runs
local binaries and a real PTY. The baseline metrics and compressed traces
are attached to `HS2-E035F5`.

| Baseline Chromium run, before HS2-36P1NP          |                           Desktop |                            Narrow |
| ------------------------------------------------- | --------------------------------: | --------------------------------: |
| Browser WebSocket data                            | 1,087,804 bytes in 1,201 messages | 1,087,804 bytes in 1,201 messages |
| Browser receive rate                              |                          354 KB/s |                          368 KB/s |
| Process write to browser arrival, p50 / p95       |                      179 / 243 ms |                        49 / 70 ms |
| Synchronous WebSocket message handling, p50 / p95 |                        0 / 0.1 ms |                        0 / 0.1 ms |
| Input to echoed WebSocket message                 |                            2.3 ms |                            2.2 ms |
| Echo paint upper bound                            |                            246 ms |                            244 ms |
| First output paint upper bound                    |                            923 ms |                            421 ms |
| Frame gaps over 50 ms                             |                                25 |                                 4 |
| Longest observed main-thread task                 |                            134 ms |                              0 ms |
| Garbage-collected retained JS heap delta          |                          +1.50 MB |                          +1.49 MB |

These are one-run development-build measurements with tracing and
screenshot-polling overhead. Process and browser timestamps share the
local machine clock. The process-to-browser interval includes PTY, server,
socket, and browser scheduling; it does not isolate network transit.
The synchronous message measure brackets terminal viewport WebSocket
listeners, not later rendering. Paint bounds include Playwright screenshot
polling, so they are deliberately conservative. The synthetic profile
uses a different output shape (1,161,600 bytes) and concurrent workspace
activity; its paint and frame-gap numbers above are context, not a direct
regression comparison.

`HS2-36P1NP` repeated the desktop Chromium WebGL profile: process-to-browser
arrival p95 was 227 ms, close to the 243 ms baseline. A bare WebSocket on the
same server and PTY had p95 1 ms at both widths. Switching only the desktop
viewport to xterm's DOM renderer reduced p95 to 5 ms with no frame gaps over
50 ms. Chromium dedicated terminals now use DOM; Firefox retains WebGL.
After that change, the full real PTY profile measured p95 5 ms desktop and
3 ms narrow, with zero frame gaps over 50 ms at both widths. These results
are local development-build samples, not a universal latency guarantee.
The bare-socket metrics, DOM comparison trace, post-change metrics, and
wide/narrow rendered terminal screenshots are attached to `HS2-36P1NP`.

`npm run profile:pty:firefox` uses the same isolated local server and
600-write OS PTY load in headless Firefox. The dedicated desktop and narrow
viewports selected WebGL and measured process-write to browser arrival p95
of 3 ms and 22 ms; a DOM-forced desktop viewport measured 5 ms. None of
the three runs recorded a frame gap over 50 ms. Park/resume switched each
WebGL viewport through DOM and back without losing its connection or
painted glyphs. This local result supports retaining Firefox WebGL; it
does not establish hardware-accelerated Firefox performance on other
machines. Metrics and before/after-resume screenshots are attached to
`HS2-527G7P`. The narrow profile mounts a standalone dedicated viewport;
the phone drawer's 80xM grid policy can still select DOM in the full app.

`npm run profile:terminal-replay` (HS2-K93QHA) measures a cold terminal attach.
For each replay size (262 144 bytes, and the 960 000 and 3 840 000 byte defaults
for 5 000 and 20 000 history lines) and each synthetic workload (this
repository's colored `git log --stat`, a generated agent transcript with spinner
redraws, and dense random text), it captures the server's scrollback frame from
Node and records its deflate and Brotli sizes. It then mounts a dedicated
viewport in Chromium at desktop size and at phone size with a 4x CPU slowdown,
on loopback and through an in-test TCP proxy that paces each direction at
1.6 Mbps down, 750 kbps up, 150 ms RTT (Lighthouse's mobile preset) or
9 Mbps down, 1.5 Mbps up, 85 ms RTT. It records the time until the replay frame
arrives, until the end marker is painted in the DOM renderer, and the retained
heap after garbage collection. The November 2026 local baseline: the replay is
one WebSocket frame of the full ring, so transfer dominates on cellular
(3.84 MB took 19.6 s to arrive on the slow profile and 3.7 s on the LTE
profile), while phone-throttled parse and render took 0.27 to 0.66 s.
Agent output deflated about 10x, Git logs about 5x, and dense text 1.3x.
With the viewer-sized cap and deflate-raw replay (§6.7.9 of [the client spec](06-clients.md)), the same
3.84 MB Git-log attach sent 187 KB and painted in 1.7 s on the slow profile (was 20.3 s) and
0.8 s on LTE (was 4.5 s); dense text, the worst case, still took 4.5 s on the slow profile.
The profile also drops each phone viewer's socket after it paints and times the reconnect.
With resume by stream offset, the reconnect carried 0 replay bytes and was live in about
0.56 s on the slow profile, mostly the first 250 ms reconnect backoff.
Phone runs request the tail-first replay explicitly (the proxy is on loopback, which would
otherwise opt out). With it, first paint on the slow profile was 0.5 to 0.8 s for every
workload and ring size, including dense text.
Results and the decision are recorded on `HS2-K93QHA`; metrics are written to
`clients/web/target/performance-traces/hs2-k93qha-replay-metrics.json`.

## Baseline observations

The warm main project costs much more to reveal than the one-ticket project.
The 138-ticket transitions usually contain around 115–136 ms of inclusive
`FunctionCall` time and 43–50 ms of `Layout`; one first narrow switch was
lighter at 94 ms and 19 ms. Switches to the small project contain around
55–66 ms of `FunctionCall` and 1–3 ms of `Layout`.
The list's rendered row count is therefore a useful explanatory variable.
Blink and WebKit list rows used `content-visibility: auto` with a 72px intrinsic
estimate, and the list stack uses block layout (`HS2-WRY9Q2`, `HS2-AHRFBW`).
`HS2-S3RGM8` removed that row `content-visibility` from lists and board columns,
because Safari painted skipped rows late while scrolling. Rows now always render,
so the layout figures below predate that change and may rise.
WebKit waits for progressive rows to settle before restoring a saved deep scroll
position, avoiding a clamp against the initial 40-row height.
In the same 138-ticket Chromium desktop and narrow profile, warm-return
layout fell to about 16–21 ms and search-clear
layout to about 19–22 ms. All rows still mount through the existing progressive
render path; deep scroll, project/view restoration, and mutation flows remain
covered by Chromium and WebKit browser tests. Ticket selection still exceeds
the painted budget in some runs and remains in `HS2-KCXMAT`.
`HS2-KCXMAT` then removed two whole-app style invalidations. First, the
measured workspace-search widths were inherited custom properties on the app
root, so every search open, close, or remeasure restyled about 5,000 elements.
They now live in one adopted stylesheet rule per toolbar, scoped to that
toolbar's open search slot, which survives Kerf morphs just as the root did.
Second, ticket motion now counts a bulk arrival from row slugs before measuring
any row. In three repeated runs each, ticket selection fell from 105–110 ms
(desktop) and 125–130 ms (narrow) to 86–94 ms at both widths. Large-project
returns with activity measured 93–102 ms, and search-clear JavaScript fell from
about 131–135 ms to 79–83 ms. What remains per click is Kerf's separate
pointer-blur collapse render pass, full-list JSX attribute serialization
(including Lucide path data), and scroll-divider remeasurement, all tracked
as upstream Kerf tickets.
Those Kerf fixes (`KF-AS24QP`, `KF-JPP0Z5`, `KF-50PA0Y`) shipped in
`@kerfjs/ui` 5.0.0-beta.95 and need no app-side adoption. On beta.95 alone,
three repeated runs measured ticket selection at 70–75 ms desktop and 77–78 ms
narrow, and every project change, including large-project returns, at 84–94 ms.
`HS2-4B8Q5D` then stopped per-render layout reads in ticket scroll memory and
motion. Once a scope's scroll destination is reached, a re-render reads no
scroll sizes unless a `MutationObserver` saw rows added or removed inside a
scroll owner, an attribute change on an owner or its ancestors, a replaced
owner, or a viewport resize. Ticket motion returns before measuring when no row
arrived, left, or changed column, and reads computed border radius once per row
class. In three repeated runs, project changes fell to 77–84 ms desktop and
69–72 ms narrow, and selection measured 65–73 ms desktop and 78–85 ms narrow.

### Restore-clearance restyle on every render (HS2-T6KRJV, 2026-12-08)

The 138-ticket `test:performance` gate (HS2-WGZMQE) runs on one worker, discards a warm-up round,
and takes the median of three repeats. On `@kerfjs/ui` 5.0.0-beta.156 it measured these medians,
with the update time in brackets:

- Ticket selection: 88 ms paint (11 ms).
- Up Next toggle: 75 ms (12 ms).
- Inspector status change: 75 ms (39 ms).

A Chromium trace with invalidation tracking (`devtools.timeline`,
`disabled-by-default-devtools.timeline.stack` and
`disabled-by-default-devtools.timeline.invalidationTracking`, around each click) shows two
style recalculations of the whole main region in every one of these interactions:

1. About 30–35 ms over roughly 4,300 elements. It lands on the first layout read after the
   render: `syncTerminalDrawerMaximum`, ticket scroll memory's `clampPosition`, or Kerf's morph
   `removeChild`.
2. About 27–30 ms over roughly 3,900 elements in the next animation frame, which Kerf's tab-bar
   `measure` pays for.

Both come from Kerf `KF-DS79PK`. The morph removes `.kui-workbench__main`'s inline `style`, which
carries the inherited `--_kui-workbench-restore-block-end` restore clearance, and Kerf's clearance
wiring re-adds it one frame later. Each change restyles every descendant.

A local experiment suppressed that property, so the morph had nothing to remove, and measured
these medians: selection 40 ms (11 ms), Up Next 24 ms (13 ms) and status change 28 ms (16 ms).
Without the churn, the app's own post-render reads cost 3–14 ms, because they only pay the one
recalculation the frame needs anyway. Batching or deferring those reads would not shorten the
paint, so they are unchanged. The fix shipped in Kerf 5.0.0-beta.157, which `HS2-AZGFMW` adopted;
`HS2-C6G9EJ` measured the result below.

### After adopting KF-DS79PK (HS2-C6G9EJ, 2026-12-08)

Same gate on `@kerfjs/ui` and `kerfjs` 5.0.0-beta.157, one worker, retries off, warm-up round
discarded, host load average 10–16 on 15 cores. Five gate runs (three of the 138-ticket test
alone, then the whole `npm run test:performance` twice), all passing. Median paint, with the
update time in brackets:

| Interaction             | beta.156    | beta.157, five runs | Predicted by the experiment |
| ----------------------- | ----------- | ------------------- | --------------------------- |
| Ticket selection        | 88 ms (11)  | 40–56 ms (11–16)    | 40 ms                       |
| Up Next toggle          | 75 ms (12)  | 25–35 ms (12–19)    | 24 ms                       |
| Inspector status change | 75 ms (39)  | 28–41 ms (16–25)    | 28 ms                       |
| Project change          | about 49 ms | 35–49 ms (11–14)    |                             |
| Workspace mode change   |             | 38–54 ms (19–28)    |                             |

A Chromium trace of the measured rounds (`devtools.timeline` plus invalidation tracking, the
same method as above) shows no whole-main recalculation for selection or status change: their
largest style recalculations are 7–11 ms over 200–600 elements, and the post-render forced
layouts total 0.6–4 ms per interaction. `.kui-workbench__main` is no longer restyled twice, so
the app's own reads (`syncTerminalDrawerMaximum`, `clampPosition`, `titleIsClipped`) stay
unchanged. Removing a ticket from Up Next still has one 26–31 ms recalculation over about 4,330
elements, attributed to the morph's `moveNode` with every ancestor reported as "Affected by
:has()". Adding it back has none. `HS2-37H7J3` isolates that restyle; the Up Next paint is
already well inside the budget.

The HS2-458QGG typing profile (below) changed little, as expected, because style recalculation
per key was already about 0.1 ms. New ticket title and details: task p50 2.3 and 2.4 ms (2.6 and
2.5 ms before); the deferred render after the last key costs 13–17 ms of main-thread time
(15–32 ms before). Workspace search: task p50 2.4 ms per key (2.0 ms before), first key median
28.3 ms (20.6–33.2 ms before) and results drawn 222.8 ms after the last key (217–239 ms before),
all within run-to-run noise at this load.

The app's measured project click-to-next-paint ranged roughly 52–92 ms
before terminal and AI activity. Returning to the large project with
activity present took 103 ms on desktop and 100 ms on narrow screens.

Clearing search repaints the large ticket list. It produced around
131–135 ms of inclusive JavaScript calls and 48–51 ms of layout across the
two viewports. Selecting a ticket also crossed the 100 ms painted UI budget
(107 ms desktop, 130 ms narrow). The Up Next mutation's optimistic paint stayed below
100 ms in this run.

Selecting a terminal tab with 12 sessions produced the largest style work:
roughly 435–447 ms of `UpdateLayoutTree` accumulated through the action
window. Creating an AI chat and switching projects with terminal activity
also produced long main-thread tasks. These results point first to DOM and
style invalidation in terminal and ticket views. Workers cannot perform DOM
layout or paint.

Dedicated terminal views now render only the selected session; the existing
keep-alive controller parks inactive viewports and restores their live DOM on
return (`HS2-9B8QHF`). In three repeated 12-session Chromium profiles,
terminal-tab style work fell from 402–467 ms to 153–167 ms on desktop and
from 396–440 ms to 136–143 ms at the narrow viewport. Paint stayed within
3–4 ms in the after runs. Kerf beta.88's whole-tab snapping added roughly
909px of end padding at this tab count, pushing the creation action under the
inspector rail; terminal tab snapping is disabled until `HS2-3P7TZV` can
restore it with a bounded Kerf strip.

Thirty AI output events over roughly 770 ms accumulated 413–494 ms of
renderer-main task time and 149–192 ms of style updates, but no single
task in that stream exceeded 50 ms. The message path deserves a bounded
worker experiment after rendering improvements; this trace does not show
it dominating an individual frame. The opt-in PTY benchmark above measures
output traffic absent from the default fixture.

### Up Next row move restyles the whole list (HS2-37H7J3, 2026-12-08)

When a ticket leaves Up Next, the morph's `moveNode` moves its row inside `.kui-list`. Chromium
then restyles the whole list in the task after the measured paint. This section isolates that
recalculation on `@kerfjs/ui` 5.0.0-beta.157, using the 138-ticket gate described above.

The cause is a Kerf rule, not a `:has()` rule. The trace marks every ancestor "Affected by
:has()", but those entries are cheap self-recalculations. Deleting every `:has()` rule in the
page still left a 4,221-element recalculation. The rule responsible is CollapsiblePanel's
left-edge restore, `.kui-collapsible-panel--left…:not(…, .kui-collapsible-panel--left…:not(…) ~ *)`.
Its universal `~ *` subject, nested inside `:not()`, makes Chromium's sibling invalidation set
"all descendants might be invalid". Invalidation tracking reports exactly that set on the list.

These measurements use a `devtools.timeline` trace without invalidation tracking. Each row is
the three measured rounds of one gate run, with CSSOM edits made after the warm-up round:

| Variant                                                      | `UpdateLayoutTree` after the move | Up Next paint |
| ------------------------------------------------------------ | --------------------------------- | ------------- |
| As shipped                                                   | 22–24 ms over 4,330 elements      | 26–28 ms      |
| Rule rewritten with a keyed `~ .kui-collapsible-panel--left` | 6–7 ms over about 800 elements    | 25–30 ms      |
| Control: an unrelated Kerf rule deleted and re-inserted      | 23–26 ms over 4,330 elements      | 24–31 ms      |

The keyed form matches the same panels, because the outer subject already carries
`.kui-collapsible-panel--left`. The painted Up Next interaction does not measurably change.
Untraced gate runs, nine samples each, gave these medians:

- As shipped or with the control edit: 24–31 ms.
- With the rewrite: 28–35 ms.

Both fall within the noise of a host load average of 7–20. The saving is about 17 ms of
main-thread work after the paint, and it grows with the list. The app makes no CSS override.
`KF-7R7XJ9` keyed the selector and extended its `css-has-cost` guard into `:not()` arguments.

**Shipped beta.159 verification (HS2-1EFT6X, 2026-12-14).** HS2-5F2DF7 adopted all four
Kerf beta.159 packages. The installed CollapsiblePanel stylesheet includes the keyed selector.
On the published Hot Sheet tree `c14a5be6f`, one native Chromium run of the same synthetic
138-ticket gate passed with one worker and retries disabled, including its 100 ms median paint
assertions. After the untraced warm-up, `devtools.timeline` recorded each of the three Up Next
removals separately. The largest renderer `UpdateLayoutTree` after the first post-click `Paint`
took 4.794, 4.759, and 4.973 ms and affected 684 elements in each round. The beta.157 stock,
keyed rewrite, and control measurements above came from separate historical runs.

## Worker boundaries

| Boundary                                                               | Gain and constraints                                                                                                                                                                                                                                                                                                                | Decision                                                                |
| ---------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| Main-thread rendering, progressive ticket rows, and terminal viewports | Owns DOM, style, layout, and xterm/WebGL; cannot be transferred to a worker. Reducing mounted work addresses the measured hot path directly.                                                                                                                                                                                        | Optimize first.                                                         |
| One dedicated change-stream worker with a project-indexed state map    | Can own socket polling, JSON validation, cursor ordering, and bounded event coalescing for all open projects. One module instance limits idle memory and copies only compact event envelopes. It needs project generations, abort, replay on restart, and a per-project queue so one busy project cannot delay others indefinitely. | Prototype after rendering work, with before/after message-burst traces. |
| One worker per project                                                 | Strong failure isolation and natural ordering, but each project duplicates worker/module memory and connection setup. Structured-cloning full ticket collections would be costly; socket ownership still requires replay on restart.                                                                                                | Defer until a shared worker demonstrably starves unrelated projects.    |
| Search and ticket sorting worker                                       | Pure search evaluation is movable, but the measured query is modest at 138 rows and server search supplies the result set. Copying rows and synchronizing generations may cost more than the saved work.                                                                                                                            | Reconsider only at larger result sets with measured CPU dominance.      |
| Terminal emulator worker                                               | xterm rendering and input are tied to DOM/canvas APIs. Offscreen rendering would be a larger compatibility project, particularly for WebKit and viewport lifecycle.                                                                                                                                                                 | Defer.                                                                  |

The change-stream path in `project-change-poll.ts` already handles cursor
continuity, polling fallback, reconnect, and cancellation. A worker move must
preserve those semantics and send compact, ordered events to
`app/runtime.tsx`; UI signals, optimistic ticket mutations, terminal
viewports, and conversation presentation stay on the main thread. The
existing warm-project cache prevents a broad worker-owned ticket-store
rewrite from being necessary for the first stage.

## Typing latency in text editors (HS2-EQTXTJ)

`HOTSHEET_TYPING_PROFILE=1 npx playwright test tests/typing-latency-profile.spec.ts` opens a real
server with 400 tickets and types 43 characters at 60 ms intervals into the search field, title,
details editor, and new-note composer, recording Chromium Event Timing (`keydown`/`input` duration
to next paint). Each draft keystroke used to write a draft signal that re-rendered the whole
workspace; the editors now publish drafts at typing pauses. Same machine and load, before and after:

| Editor   | Keystrokes over 16 ms | `input` handlers (avg)                    |
| -------- | --------------------- | ----------------------------------------- |
| Title    | 43/43 to 3/43         | 11.2 ms to 0.2 ms                         |
| Details  | 43/43 to 2/43         | 10.7 ms to 0.1 ms                         |
| New note | 43/43 to 0/43         | 14.1 ms to 0 ms                           |
| Search   | 43/43 to 43/43        | 5.8 ms (unchanged; tracked in HS2-X72PD6) |

Headless Chromium on a fast machine understates Safari and large live projects, where the same
per-keystroke render scaled into the 50–100 ms the report describes. Run the profile on a quiet
machine; concurrent builds shift the paint component by several milliseconds.

## Typing latency in the new ticket dialog and other fields (HS2-458QGG)

The profile now also types into the new ticket dialog, the inspector's tag editor, a settings
field (Notifications' Link Origin) and the terminal drawer. It adds a sub-frame probe (each
keystroke's synchronous task, from a window capture `keydown` to the next task), Chromium's
renderer metrics split per key into script, style recalculation and layout while typing, and
the main-thread cost after the last key (the deferred draft publish). `HOTSHEET_TYPING_CPU=<label>`
prints a CPU profile's top self-time functions for one field. Same machine, 400 tickets, 2026-12-08:

| Field              | Task p50 before → after | Script per key before → after | Keydowns over 16 ms before → after |
| ------------------ | ----------------------- | ----------------------------- | ---------------------------------- |
| New ticket title   | 11.5 ms → 2.6 ms        | 10.0 ms → 2.2 ms              | 27/43 → 2/43                       |
| New ticket details | 11.4 ms → 2.5 ms        | 10.0 ms → 0.6 ms              | 23/43 → 2/43                       |

Each key in the dialog wrote `composerTitle` or `composerDetails`, which `HotSheetApp` reads,
so every key re-rendered and morphed the whole app. Style recalculation per key was only about
0.1 ms on this path, so the Workbench custom-property churn (Kerf `KF-DS79PK`, `HS2-C6G9EJ`) was
not the per-key cost here; it adds to each deferred render. The single deferred render after
the pause now costs 15–32 ms of main-thread time once typing stops.

Unchanged and already within a frame: the inspector title, details and new note, the linked
reader, the settings field and the tag combobox (1.8–4.3 ms task p50; 0.4–1.6 ms script). The
terminal drawer's keystrokes change no app state. The only DOM writes outside xterm are its
viewport's own sizing-claim attributes, throttled to once a second. Its 0.6 ms of script per key
is xterm's, and its frame time is xterm's own rendering. Search typing costs 2.0 ms task p50.
Its occasional slow keys fall on the app renders a search causes: the first key, which starts
searching, and arriving results. Those renders' cost is dominated by the forced layout in
`syncTerminalDrawerMaximum` (`HS2-T6KRJV`).

## Typing latency in the remaining dialog fields (HS2-VX4PW6)

A second opt-in profile test types into the fields of the dialogs that open over the ticket list,
plus one settings field, in the same 400-ticket project (same machine, 2026-12-08, keys 60 ms
apart, 43 keys per field):

| Field                                | Task p50 before → after | Script per key before → after | Keydowns over 16 ms before → after |
| ------------------------------------ | ----------------------- | ----------------------------- | ---------------------------------- |
| New Group name                       | 12.4 ms → 2.4 ms        | 10.6 ms → 0.9 ms              | 43/43 → 2/43                       |
| Note metadata timeline summary       | 13.1 ms → 2.9 ms        | 11.3 ms → 0.6 ms              | 43/43 → 0/43                       |
| Prepare Terminal Text                | 12.4 ms → 2.7 ms        | 10.9 ms → 1.8 ms              | 43/43 → 2/43                       |
| Not Working note (already coalesced) | 2.3 ms → 2.5 ms         | 0.5 ms → 1.9 ms               | 0/43 → 2/43                        |
| Saved view name (already coalesced)  | 2.2 ms → 3.0 ms         | 0.5 ms → 0.7 ms               | 3/43 → 2/43                        |
| Blocker search (already coalesced)   | 2.4 ms → 2.7 ms         | 0.5 ms → 0.6 ms               | 2/43 → 2/43                        |

The three fields over a frame wrote a dialog signal that `HotSheetApp` reads, so each key
re-rendered the app. They now publish through `coalescedDraft`; the remaining small differences
in the already coalesced rows are run-to-run noise. A settings field (Project guidance's
repository) costs 4.8 ms task p50 because the settings view does not render the ticket list; the
other settings text fields (permission rules, commands, trash retention) are in the same view and
were left as they are. The AI conversation composer writes `conversationDrafts`, which the app
reads, the same way; it is coalesced the same way but needs an AI provider fixture to profile
(`HS2-Q46GS8`). The permission card's pattern expression writes a plain `Map`, not a signal, and
the Add Disk path is on the standby screen without a ticket list, so neither renders the app per
key.

## Workspace search's first keystroke (HS2-XQ3FZW)

`HOTSHEET_TYPING_PROFILE=1 npx playwright test tests/typing-latency-profile.spec.ts -g "first keystroke"`
clears the workspace search and types a query matching one of 400 tickets, six rounds with the
first round discarded. It reports the first key apart from the rest, and the time from the last
key until the single matching row is drawn. `HOTSHEET_TYPING_CPU=search-first` profiles the first
key alone.

Before the change, the first character counted as a structural edit. It published `searchQuery`
at once, which swapped the list for the searching state in the middle of typing. That render
also spilled into the second key. Now the first character waits for the typing pause like any
other key. Enter ends the pause, and clearing still publishes at once. Edits inside the search
field no longer make the workspace toolbar refit, which forced a synchronous layout.

Three runs each, same machine, load average about 12, 2026-12-08:

| Measure                                  | Before                 | After                  |
| ---------------------------------------- | ---------------------- | ---------------------- |
| First key task, median of each run       | 38.6, 37.0, 39.4 ms    | 20.6, 24.8, 33.2 ms    |
| Later keys task p90                      | 16.9, 10.5, 14.6 ms    | 4.5, 5.0, 5.7 ms       |
| Later keys task max                      | 139.9, 152.9, 117.8 ms | 20.7, 8.1, 142.5 ms    |
| Results drawn after the last key, median | 210.0, 210.3, 224.6 ms | 218.1, 216.7, 239.0 ms |

- Results still arrive at the typing pause plus one server round trip. The difference is within
  run-to-run noise under this load.
- What the first key still costs is Kerf's `SearchField`. Its render reads
  `model.structure.value`, whose `hasQuery` flips on the first character and re-renders the
  whole app. This is Kerf gap KF-AYTQ2P, and HS2-HDX7PW adopts the fix.

Kerf 5.0.0-beta.158 (HS2-G63H0T) binds the field's empty/non-empty chrome in place (KF-AYTQ2P),
so the first character no longer re-renders the app (HS2-HDX7PW). No app change was needed.
Same profile, same machine, load average about 5.5, 2026-12-10, back to back:

| Measure                                  | beta.157            | beta.158            |
| ---------------------------------------- | ------------------- | ------------------- |
| First key task, median of each run       | 22.8, 22.7, 23.7 ms | 6.3, 5.7, 6.1 ms    |
| Later keys task p90                      | 4.4, 4.3, 4.3 ms    | 4.3, 4.5, 4.3 ms    |
| Results drawn after the last key, median | 222.4, 223.3, 221.0 | 221.2, 222.9, 222.4 |

The first key now fits well within a frame. `tests/search-typing-coalescing.spec.ts` pins it by
structure: no app render pass inside the typing pause after the first key. That assertion fails on
beta.157. The case uses a paused browser clock to sample the real field and list through the
150 ms debounce boundary, independently of the host's animation frame cadence (HS2-FH88FS).

## Typing latency in the AI conversation composer (HS2-Q46GS8)

Another opt-in profile test, `profiles per-keystroke latency in the AI conversation composer`,
types into the composer of the drawer chat (New Drawer Item › AI Chat) and of the dialog chat
(the project sidebar's Open Codex Conversation). `hs-fake-agent` emulates terminal output, not a
drive provider, so the test layers a scripted Codex drive (the AI catalog and settings,
connection create and turns, and the `/ws/poll` long poll that carries `drive_updated` and
`turn_event`) over the real 400-ticket server, in the shapes of `providers.spec.ts`. Each chat
first gets 20 answered turns of Markdown (40 messages). A chat's composer is disabled while its
own turn runs, so the last two rows type into the dialog chat while the drawer chat, still
mounted behind it, has a turn running, first silent and then streaming a chunk every 100 ms.

Same machine, 2026-12-08, keys 60 ms apart, 43 keys. "Before" publishes the draft on every key
(the composer before HS2-VX4PW6); "after" is the shipped `scheduleDraft` coalescing:

| Composer                           | Task p50 before → after | Script per key before → after | Keydowns over 16 ms before → after          |
| ---------------------------------- | ----------------------- | ----------------------------- | ------------------------------------------- |
| Drawer chat                        | 13.1 ms → 2.5 ms        | 11.7 ms → 0.9 ms              | 42/43 → 2/43                                |
| Dialog chat                        | 13.8 ms → 2.4 ms        | 12.7 ms → 1.0 ms              | 43/43 → 4/43                                |
| Dialog chat, drawer turn running   | 14.6 ms → 10.5 ms       | 13.3 ms → 2.2 ms              | 43/43 (p50 32 ms) → 28-43/43 (p50 16-32 ms) |
| Dialog chat, drawer turn streaming | 35.6 ms → 11.6 ms       | 29.2 ms → 9.0 ms              | 43/43 (p50 48 ms) → 43/43 (p50 32 ms)       |

Style and layout stay under 0.3 ms per key in every idle row. The running-turn row varied between
two runs of the shipped code (28/43 and 43/43 over 16 ms); the other rows were stable. The composer itself is now well
under a frame, so it needs no further change. Two costs remain outside it:

- Each streamed output chunk writes `conversationStates`, which `HotSheetApp` reads, so every
  chunk re-renders the whole app and its 400-row list (about 15 ms of script per chunk). Any text
  field then misses frames while a chat answers (`HS2-G2AN7J`, fixed below).
- A running turn with no output adds about 7 ms of non-script main-thread time per key interval
  (the probe's task p50 rises from 2.4 ms to 10.5 ms while script stays at 2.2 ms); `HS2-G2AN7J`
  identifies it in the same pass.

## Streamed AI output updates only its bubble (HS2-G2AN7J)

The streaming row above came from the app render. Each `turn_event` output chunk wrote
`conversationStates` and scheduled `conversationRenderRevision` (80 ms coalescing, HS2-0PFQ8V).
`HotSheetApp` reads that revision whenever a chat is visible, so a chunk every 100 ms meant one
whole-app render per chunk. The CPU profile shows `toSegment`, `jsx`, `scanStatic`, marked
`inlineTokens`, `TicketRow`, `SummaryRow` and `syncTerminalDrawerMaximum`.

Now the streaming message's Markdown body is a client-updated slot (`data-morph-skip-children`).
`streamedContentOnly` recognizes a chunk that only adds text. That chunk updates the state
(persisted as before) and `syncConversationStreams` morphs the bubble with the same
`renderMarkdown`, then keeps the transcript following its end, once per task. The app render is
deferred to a catch-up within a second. Every other event still renders the app, and the final
render after `done` owns the bubble again.

Same profile step (dialog chat composer, drawer chat streaming a chunk every 100 ms), 43 keys
60 ms apart, 2026-12-08. The "after" runs were under heavier machine load (the idle dialog row
rose from 2.3 to 2.3-4.5 ms task p50):

| Measure                   | Before  | After (three runs) |
| ------------------------- | ------- | ------------------ |
| Script per key            | 12.1 ms | 2.3, 2.1, 2.9 ms   |
| Main-thread tasks per key | 23.3 ms | 10.0, 5.8, 7.7 ms  |

Streaming now costs the same script as a silent running turn (2.2-2.9 ms per key). The keydowns
still over 16 ms in both rows are not script. Pausing the page's animations during the silent
running row dropped the probe's task p50 from 10.8 ms to 2.3 ms and keydowns over 16 ms from 28/43
to 2/43, while TaskDuration per key stayed at 4.4 versus 4.2 ms. The one running animation is the
Kerf `LoadingSpinner` in the turn-progress `Badge`. Its rotation keeps Chromium producing
main-thread frames, so a keystroke waits for a frame before it paints. Kerf gap KF-VYET8E
closed without a spinner change (HS2-8VM2Y8 below). The remaining script is the turn clock's whole-app render once
a second (HS2-AP0W1V).

## Running-turn clock updates only its text (HS2-AP0W1V)

While any AI turn ran, the HS2-XV1VCR turn clock scheduled the conversation render revision once a
second, so each tick re-rendered the whole app and its 400-row ticket list just to advance the
progress line's elapsed and last-activity text and the chat tile summaries. HS2-G2AN7J's
content-only chunks also deferred an app render within a second for the same text.

Now `turn-clock-text.ts` gives the clock a signal. The progress line's label and the tab and tile
summaries are Kerf value holes (`computed` over that signal and the conversation state, Kerf rule
"values bind, structure re-renders"), so a tick or a chunk updates only those text nodes. A tick
renders the app only when a value a Kerf UI prop takes as a plain string changed: the progress
state (a turn becoming stuck), the stuck `StateBanner` title and detail, or the dialog header's
`ToolbarText` description. Content-only chunks no longer defer an app render. Those remaining
plain strings are HS2-2F5K7F.

Same profile (`tests/typing-latency-profile.spec.ts`, conversation composer, real Chromium, real
`hotsheet-server`, 400 tickets), 43 keys 60 ms apart, 2026-12-08. The base already had
HS2-G2AN7J. Idle dialog typing was 0.78-0.91 ms of script per key in all three runs:

| Dialog chat composer row | Measure                   | Before  | After (two runs) |
| ------------------------ | ------------------------- | ------- | ---------------- |
| Drawer turn running      | Script per key            | 1.71 ms | 0.83, 1.01 ms    |
| Drawer turn running      | Main-thread tasks per key | 4.41 ms | 3.32, 3.97 ms    |
| Drawer turn streaming    | Script per key            | 2.23 ms | 1.54, 1.54 ms    |
| Drawer turn streaming    | Main-thread tasks per key | 6.21 ms | 6.24, 6.43 ms    |

A silent running turn now costs the same script as no turn at all. While streaming, the remaining
script is the per-chunk bubble morph. The keydowns over 16 ms in both rows are still the Kerf
`LoadingSpinner` frame cadence (KF-VYET8E, HS2-8VM2Y8), not script. The browser spec
`advances a running turn clock without re-rendering the app each second` pins zero app render
passes over three ticks, and the HS2-G2AN7J spec now pins zero over twelve chunks.

## The running-turn spinner after Kerf beta.158 (HS2-8VM2Y8)

Kerf closed KF-VYET8E without changing `LoadingSpinner`: it measured the spinner at about 7 ms
per key, and rotating a wrapper element measured no better. Kerf UI 5.0.0-beta.158 still rotates
the outer SVG. The buffered `commitDelay` typing (KF-FBNMEZ, KF-AQ4Z5K) that Kerf shipped in its
place targets script cost, which the conversation composer no longer has (HS2-AP0W1V).

Same profile (`tests/typing-latency-profile.spec.ts`, conversation composer, real Chromium, real
`hotsheet-server`, 400 tickets), 43 keys 60 ms apart, three runs on 2026-12-09 on Kerf UI
5.0.0-beta.158:

| Row                           | Probe task p50 (G2AN7J) | Probe task p50 (three runs) | Keydowns over 16 ms (three runs) |
| ----------------------------- | ----------------------- | --------------------------- | -------------------------------- |
| Dialog composer, idle         | n/a                     | 3.0, 3.1, 3.0 ms            | 5, 7, 5 of 43                    |
| Dialog composer, turn running | 10.8 ms; 2.3 ms paused  | 10.4, 11.0, 10.4 ms         | 35, 43, 33 of 43                 |
| Dialog composer, streaming    | n/a                     | 10.4, 9.7, 11.0 ms          | 43, 43, 32 of 43                 |
| Dialog composer, turn stuck   | n/a                     | 11.7, 11.0, 10.7 ms         | 35, 33, 43 of 43                 |

The running rows are unchanged: while the turn-progress spinner rotates, a keystroke still waits
up to one frame (probe p90 about 17 ms) before it paints, and its Event Timing duration rounds to
16-32 ms. Pausing the page's animations removed that wait in HS2-G2AN7J's run. The app does not override
`.kui-*` styles to stop the animation; with `prefers-reduced-motion: reduce` Kerf stops it.

## A stuck turn's banner changes once a minute (HS2-2F5K7F)

After HS2-AP0W1V, a turn that may be stuck still rendered the whole app once a second. Kerf UI
5.0.0-beta.157's `StateBanner` takes `title` and `detail` only as plain strings, and the detail
named what the turn was doing to the second (`Running Bash · 6m 2s`). The detail now uses whole
units like its title (`Running Bash · 6m`). The banner is a polite `role="status"`, so this also
stops its text changing, and being re-announced, every second. A stuck turn now renders the app
only when a minute rolls over. The dialog header's `ToolbarText` description still renders the
app once a second during the dialog chat's own turn's first minute. That waits on Kerf gap
KF-DV0HVG (bound-value text props), adopted by HS2-STQPAD.

HS2-STQPAD (2026-12-09) adopts KF-DV0HVG from Kerf UI 5.0.0-beta.158: the stuck banner's title
and detail and the dialog header's description are now bound to the turn clock. The dialog chat's
own first minute and a stuck minute rolling over no longer render the app. The HS2-2F5K7F browser
spec now pins zero app render passes over ten ticks of the dialog's working turn, and no turn-clock
render when the stuck minute rolls over. The typing profile is unchanged within noise, since a
stuck drawer turn already rendered at most once a minute (stuck row: 1.00 ms script and 4.11 ms
main thread per key on a loaded host).

Same profile, with a new row: the drawer chat's turn has been silent for 200 s, so its stuck
banner shows while the dialog chat's composer is typed into (the fixture's `Stall` turn).
2026-12-08, base HS2-AP0W1V. Idle dialog typing was 0.87-0.93 ms of script per key in all runs:

| Dialog chat composer row | Measure                   | Before  | After (two runs) |
| ------------------------ | ------------------------- | ------- | ---------------- |
| Drawer turn stuck        | Script per key            | 1.54 ms | 0.70, 0.53 ms    |
| Drawer turn stuck        | Main-thread tasks per key | 4.45 ms | 3.59, 3.13 ms    |

The browser spec `keeps a stuck dialog turn from re-rendering the app each second` counts app
render passes over ten clock ticks inside one minute: 10 before, 0 after. It also checks that the
title, detail and header still advance when the minute rolls over.

## Typing while an AI turn streams tool activity (HS2-ZJERE6)

Measured 2026-12-09 with the opt-in spec's `profiles typing in ticket editors while an AI turn
streams` run (Vite dev build, real Chromium, synthetic 400-ticket project). The drawer chat's
scripted turn sends an event every 50 ms (`HOTSHEET_TYPING_CHUNK_MS`). The run types 60 keys at
60 ms into the inspector's details editor and the workspace search field. `HOTSHEET_TYPING_THROTTLE=4`
slows the renderer's CPU 4x. The run reports Event Timing, a keydown-to-next-frame probe, Long
Animation Frames by script invoker, and a sampled CPU profile bucketed into Kerf phases and app code.
`HOTSHEET_TYPING_TRACE_DIR` also saves Chromium Performance traces.

Text-only `output` chunks keep the HS2-G2AN7J bubble path and add almost nothing. A tool-using
turn rotates `native_activity`, `usage` and `output`. Each non-text event schedules the 80 ms
conversation render, which renders the whole app while a chat is open (HS2-BWXC69):

| Typing in (4x CPU)            | Keydown-to-next-frame p50 / p95 / max | Long frames ≥50 ms | Render scheduler flush time |
| ----------------------------- | ------------------------------------- | ------------------ | --------------------------- |
| Details, turn running, idle   | 14.8 / 23.4 / 28.1 ms                 | 1                  | 0                           |
| Details, text-only stream     | 16.0 / 24.1 / 25.4 ms                 | 1                  | 0                           |
| Details, tool-activity stream | 17.8 / 26.2 / 28.8 ms                 | 35 (2159 ms)       | 1888 ms over 34 passes      |
| Search, tool-activity stream  | 20.7 / 121.4 / 221.8 ms               | 39 (4362 ms)       | 3090 ms over 32 passes      |

The same search run without throttling: p95 20.1 ms, max 34.6 ms, and about 15 ms per pass. In
the 4x search run's CPU profile, Kerf `morph` takes 1231 ms (KF-D1C1ME), and Kerf template building
(`jsx`, segments, `scanStatic`) takes 918 ms (KF-6YWB4V). App code takes 1218 ms. Of that, the
400 rebuilt `TicketRow`s are HS2-49RW6Q, and the post-render layout reads (`syncTerminalDrawerMaximum`
287 ms, `followConversationEnd` 238 ms) are HS2-4MBA30. A title-clip observer on `document.body` also
re-measures titles on every stream chunk (HS2-8R0NV7).

HS2-BWXC69 (2026-12-09) stops a tool step from rendering the app. A turn event that changes only the
running turn's progress text and timing, or an output chunk stamped with a changed in-flight tool,
now updates the progress line, summaries and bubble in place. The app renders only when a plain
value the last render recorded goes stale, for example when the line switches between working and
a running tool. The profile gained a `tools` stream: server-stamped output and tool steps
alternating every 50 ms, with no usage, since providers report usage once per turn. Same run, 4x CPU:

| Tool-steps stream (4x CPU) | Measure                               | Before                 | After                 |
| -------------------------- | ------------------------------------- | ---------------------- | --------------------- |
| Details editor             | Render scheduler flushes              | 33 (3578 ms)           | 0                     |
| Details editor             | Long frames ≥50 ms                    | 34 (4947 ms)           | 1 (119 ms, autosave)  |
| Details editor             | Main-thread tasks per key             | 93.1 ms                | 32.2 ms               |
| Details editor             | Event Timing keydown p50 / p90 / max  | 32 / 48 / 48 ms        | 24 / 32 / 32 ms       |
| Search field               | Render scheduler flushes              | 31 (2717 ms)           | 0                     |
| Search field               | Long frames ≥50 ms                    | 35 (3543 ms)           | 4 (352 ms)            |
| Search field               | Keydown-to-next-frame p50 / p95 / max | 13.5 / 24.6 / 111.4 ms | 15.4 / 24.6 / 89.5 ms |
| Search field               | Event Timing keydown p50 / p90 / max  | 40 / 48 / 136 ms       | 24 / 32 / 80 ms       |

The `activity` stream, which adds a usage event every third step, still renders on each usage
event (29–30 flushes), as intended: usage changes the message's footer structure.

## Ticket rows skip unrelated app renders (HS2-49RW6Q)

An app render pass caused only by an AI turn's tool activity (HS2-BWXC69) re-ran every
`TicketRow` template in the workspace list (about 400 rows). All of that markup then went
through Kerf's static scan and morph. The workspace and terminal-rail lists and boards now pass a
`listKey`, and their rows render through keyed Kerf `each()` lists. A pure interner
(`clients/web/src/ticket-row-items.ts`) keeps each ticket's final row props object while nothing
it renders has changed. Kerf's per-item cache then skips the row template, and the row's markup
leaves the mount's static HTML. A changed ticket gets a new object, and only its row renders and
morphs. The confidence feature flag, the one signal a row reads, is the list's `cacheKey`. The
milestone inspector, the orchestration timeline and demos pass no key and keep plain mapped rows.

The test is the HS2-ZJERE6 streaming typing profile: the synthetic 400-ticket project, a
tool-activity event every 50 ms, 60 keys at 60 ms, and 4x CPU throttle in Chromium on the Vite dev
build. Two runs each, 2026-12-09, base `19bc9bd61`. Times are sampled CPU over the run:

| Typing in | Measure                                   | Before (two runs)          | After (two runs)           |
| --------- | ----------------------------------------- | -------------------------- | -------------------------- |
| Details   | Kerf `renderStaticPhase` (all app passes) | 1351, 1378 ms              | 825, 770 ms                |
| Details   | `TicketList` inclusive                    | 360, 360 ms                | under 60, 47 ms            |
| Details   | Kerf `scanStatic` / `morphStaticChange`   | 217 / 270 ms               | 60 / 86 ms                 |
| Details   | Long animation frames of 50 ms or more    | 18 (1032 ms), 24 (1438 ms) | 9 (683 ms), 8 (575 ms)     |
| Details   | Main-thread tasks per key                 | 42.8, 43.8 ms              | 40.7, 38.2 ms              |
| Search    | Kerf `renderStaticPhase`                  | 2129, 2296 ms              | 906, 840 ms                |
| Search    | Kerf `morphStaticChange`                  | 1120, 1169 ms              | 262, 256 ms                |
| Search    | Long animation frames of 50 ms or more    | 34 (3343 ms), 36 (3760 ms) | 36 (2347 ms), 26 (1575 ms) |
| Search    | Long-frame blocking time                  | 1594, 1889 ms              | 464, 217 ms                |
| Search    | Main-thread tasks per key                 | 70.0, 79.0 ms              | 54.4, 47.1 ms              |

Interning costs 40-50 ms over the run, about 1.3 ms per app pass at 4x. Keydown-to-next-frame p50
did not change within noise (13-17 ms). The remaining pass cost is the rest of the app render
(HS2-BWXC69), Kerf template building (KF-6YWB4V), and post-render layout reads (HS2-4MBA30). The
DOM test `clients/web/src/components/ticket-list-keyed-rows.dom.test.ts` pins zero row template
renders and zero row mutations for an unrelated render, in the list and in the columns.

## Hot-path collections beyond the ticket rows (HS2-7PRNC5)

HS2-7PRNC5 inventoried every JSX `.map()` collection in `clients/web/src` and pinned each one with
a reason in `clients/web/src/each-collection-policy.test.ts` (see "Collections" in
[ui-design-philosophy.md](ui-design-philosophy.md)). To find which remaining collection costs the
most per app pass, it ran the HS2-ZJERE6 `details streaming tool activity` profile at 4x CPU with
the transcript at two sizes. `HOTSHEET_TYPING_EXCHANGES` (default 10) sets how many exchanges the
drawer chat holds before typing starts. Measured 2026-12-10, sampled CPU over the run:

| Transcript size | `AIConversation` inclusive |
| --------------- | -------------------------- |
| 10 exchanges    | 64 ms                      |
| 40 exchanges    | 174 ms                     |

The transcript is the on-screen collection whose cost grows with its size. A prototype that keyed
the transcript through `each()` over interned one-element rows took it below the profile's
top-30 cutoff (54-57 ms). It did not ship:

- Kerf's `each()` replaces a changed row's node instead of morphing it (KF-QA5GRS). The streaming
  answer changes on every usage event, so keying it raised a post-render layout read from 43 to
  289 ms. Leaving the running turn's rows plain fixed that.
- Replacing rows still lost focus on a selected message and broke the composer's clearance after a
  turn in the conversation Playwright suites.

HS2-P5FKWX implements the transcript conversion below. HS2-SXAJFJ measured the Workers columns
and Jobs list and kept them on `.map()` as bounded (see its section below). HS2-0BGD46 measured 40 timeline entries at about 0.4 ms per
jsdom template pass. The timeline renders only on its own tab and keeps its existing renderer.

### Ticket notes during a streamed turn (HS2-0BGD46)

Kerf 5.0.0-beta.159 preserves a changed snapshot row in place when its top-level element
keeps its tag and a unique stable `data-key` or `id` (KF-QA5GRS, KF-GS850A). Each ticket
notes surface uses one keyed collection and the existing note frame identity. A note stays
in the same collection as its editor opens and closes. Unchanged note data reuses row objects, while
attachment-bearing notes keep the current ticket index resolver and permission/menu changes
still invalidate affected presentation.

The `HOTSHEET_TYPING_NOTES` option gives the selected synthetic ticket exactly that many
visible notes. Use the existing streamed Details workload with matching native fixture and
browser builds before and after the renderer change.

```sh
HOTSHEET_TYPING_PROFILE=1 HOTSHEET_TYPING_THROTTLE=4 HOTSHEET_TYPING_NOTES=41 \
HOTSHEET_TYPING_ONLY='details streaming tool activity' \
  zsh -ic 'npx playwright test tests/typing-latency-profile.spec.ts --browser chromium --workers=1 --retries=0 -g "profiles typing in ticket editors while an AI turn streams"'
```

On 2026-12-13, arm64 macOS and the Vite build ran two retries-off samples on each renderer
with the same fixture, 41 visible notes, a 4x Chromium CPU slowdown, and 60 typed keys per sample.
Both pairs use the fd92 web base and source-equivalent f239 native fixtures. The candidate
adds the keyed renderer.

| Metric                                         |      Mapped notes |     Keyed notes |
| ---------------------------------------------- | ----------------: | --------------: |
| `LoadedTicketNotes` inclusive sampled CPU      | 182.42, 174.97 ms | 14.25, 15.64 ms |
| Kerf `renderStaticPhase` inclusive sampled CPU |     1112, 1035 ms |     660, 689 ms |
| Keydown-to-next-frame p95                      |     30.2, 27.6 ms |   27.1, 27.3 ms |

The notes renderer used about 92% less sampled CPU in this workload. One-minute machine load
was 7.69 before the baseline pair and 5.71 before the candidate pair. The two samples per side
show less rendering work. The observed p95 changes range from 0.3 to 3.1 ms amid that load difference.

### Attachment inspector during a streamed turn (HS2-TXYXYY)

Measured on 2026-12-13 at `fb1f4454f` on arm64 macOS with Chromium 153, the Vite dev build and
the HS2-ZJERE6 synthetic 400-ticket project. The attachment tab stayed open while a scripted
drawer turn streamed tool activity and the same 60 keys went into workspace search. The renderer
ran at 4x CPU throttle. `HOTSHEET_TYPING_ATTACHMENTS` selects the synthetic count, including
zero for the control. The 40-attachment fixture has four batches with text files and small images.

After building the isolated browser fixtures, run from `clients/web` with the selected count:

```sh
HOTSHEET_TYPING_PROFILE=1 HOTSHEET_TYPING_THROTTLE=4 HOTSHEET_TYPING_ATTACHMENTS=40 \
  zsh -ic 'npx playwright test tests/typing-latency-profile.spec.ts --browser chromium --workers=1 --retries=0 -g "profiles typing in ticket editors while an AI turn streams"'
```

| Order and capture | Attachments | `TicketAttachments` sampled CPU | Key-to-frame p50 / p95 | Frames ≥50 ms | Traced render flushes |
| ----------------- | ----------- | ------------------------------- | ---------------------- | ------------- | --------------------- |
| First pair        | 0           | 8.50 ms                         | 23.8 / 152.6 ms        | 31            | —                     |
| First pair        | 40          | 183.42 ms                       | 23.3 / 41.2 ms         | 33            | —                     |
| Reverse, traced   | 40          | 176.31 ms                       | 26.0 / 46.0 ms         | 39            | 29                    |
| Reverse, traced   | 0           | 6.63 ms                         | 25.1 / 41.4 ms         | 35            | 29                    |

At 40 attachments the tab adds 170–175 ms sampled CPU over the run, about 6 ms per equivalent
flush in the trace pair. The 29 traced flush callbacks took 1,433 ms with the attachments and
1,132 ms with zero. Median key-to-frame time changed by at most 0.9 ms in either pair and the
p95 effect did not reproduce. Keep the mapped tab to preserve the current batch-label and filename
editor behavior. This measurement covers the open tab at 40 attachments under the scripted load.

### Keyed transcript history (HS2-P5FKWX)

Settled transcript rows keep stable render identity across unrelated updates. The latest exchange
keeps its existing elements during streaming and turn completion. It joins the keyed history on
the next send, when the app already follows the newest message. A replaced message row or activity
disclosure regains focus only within the same transcript and presentation.

Measured on the local Mac on 2026-12-12, one stock and one rebuilt Chromium run at each exchange
count. The synthetic 400-ticket project ran the `details streaming tool activity` profile with 4x
renderer CPU throttling. One-minute system load ahead of the runs ranged from 12.6 to 17.0. These
values are sampled inclusive CPU over each run.

| Exchanges | Stock `AIConversation` | Rebuilt `AIConversation`      | Stock → rebuilt `renderStaticPhase` |
| --------- | ---------------------- | ----------------------------- | ----------------------------------- |
| 10        | 133 ms                 | Outside top 30 (83 ms cutoff) | 1,234 → 1,085 ms                    |
| 40        | 317 ms                 | Outside top 30 (83 ms cutoff) | 1,448 → 1,179 ms                    |

`ai-conversation-keyed-rows.dom.test.ts` pins stable history across a draft change and an equal
rebuild, focus after message selection and disclosure, and the same latest response element across
turn completion. The real drawer and dialog tests cover selection and composer clearance.

## Workers columns and Jobs list per unrelated pass (HS2-SXAJFJ)

HS2-7PRNC5's collection inventory left two view-scoped collections on plain `.map()`. They are
`WorkerColumns`, every worker's grouped tickets, and `JobsList`, the Job groups. While the Workers
view or a Jobs list is open, every app pass rebuilds and morphs them.

Measured 2026-12-10 with the opt-in `tests/collection-pass-profile.spec.ts`
(`HOTSHEET_TYPING_PROFILE=1`), on the Vite dev build in real Chromium. The spec mounts the
production component with synthetic data next to one unrelated signal. It then times 60 passes
that change only that signal, the shape of an AI turn's tool step (HS2-BWXC69), after one warm-up
run. Each time is the synchronous render plus morph. The empty baseline is 0.0-0.1 ms.

| View (per pass)                                 | DOM nodes | 4x CPU p50 / p90  | 1x CPU p50 / p90 |
| ----------------------------------------------- | --------- | ----------------- | ---------------- |
| Workers 6 x 3 (realistic)                       | 809       | 2.3 / 3.0 ms      | 0.5 / 0.8 ms     |
| Workers 12 x 10                                 | 4,721     | 10.7 / 12.8 ms    | 2.5 / 3.0 ms     |
| Workers 16 x 9 (about the next-plan cap)        | 5,701     | 12.0-13.7 / 15 ms | 2.9 / 3.2 ms     |
| Workers 20 x 20 (beyond the cap, not reachable) | 15,265    | 30.8 / 32.2 ms    | 7.1 / 7.3 ms     |
| Jobs 8 (realistic)                              | 125       | 0.6 / 1.0 ms      | 0.1 / 0.2 ms     |
| Jobs 64 (per-checkout cap)                      | 965       | 3.2-3.6 / 4.4 ms  | 0.8 / 1.0 ms     |

Both collections have caps:

- Jobs: a checkout keeps at most 64 Jobs (`max_jobs` in `crates/hotsheet-jobs/src/store.rs`).
- Workers: tickets come from one claim per worker plus the coordinator's next plan, which holds at
  most 128 rows (`MAX_PLAN` in `crates/hotsheet-coordination/src/coordination/next_plan.rs`).

At realistic sizes, either costs a few milliseconds a pass at 4x and under 1 ms unthrottled. At
their caps the Jobs list stays under 5 ms at 4x. The Workers view reaches about 12-14 ms at 4x
(3 ms unthrottled). That is close to what the 400-row ticket list cost before HS2-49RW6Q.

Since HS2-BWXC69, tool steps no longer render the app, so a streaming turn rarely makes these
passes. The decision is to keep both on `.map()`, recorded as bounded (Jobs ≤ 64, Workers ≤ 128
planned plus one claim per worker). A keyed `each()` would also replace a changed row's node
(KF-QA5GRS) inside a view that keeps a selected ticket. Re-run the spec if the plan cap rises or
the Workers view starts rendering on frequent events.

## Server CPU on the maintainer host (HS2-MWZWGZ)

Measured 2026-12-08 on the maintainer's own `hotsheet-server` (local-host-snapshot launcher),
read-only: `ps`, `top -l 37 -s 5 -pid <pid>` (about 3 minutes) and a 10 s `sample <pid> 10`. The
UI was open but idle. Agent sessions were not: the 6,514-ticket store took about 12 commits a
minute, and Claude terminals sent their hooks.

| Measure                                   | Value                                       |
| ----------------------------------------- | ------------------------------------------- |
| Lifetime average (9 h, `ps`)              | 7.4% of one core                            |
| 3-minute window (`top`, 5 s steps)        | 23% average, 0-56% per step                 |
| `POST /terminals/{id}/claude-activity`    | about 18 a minute, p50 696 ms, p90 1,279 ms |
| Share of on-CPU samples, claude-activity  | about 850 of about 1,400                    |
| Share of on-CPU samples, sync claim check | about 565 of about 1,400                    |

Each Claude hook called `metrics::active_ticket_for_workers`, which YAML-parsed every ticket in
the store to find the terminal worker's claim. Now `FsStore::started_tickets_claimed_by` reads at
most 4 KiB of each file's frontmatter and parses only a file whose `status` is `started` and whose
`claimed_by` may be that worker, following the HS2-ZXFNE6 slug lookup. In a debug build on a
synthetic 6,500-ticket store under the same agent load, the lookup took 126-191 ms. The full
listing took 448-634 ms. The test `hs2_mwzwgz_attribution_parses_only_possible_claims` covers
it. One change in behavior: a corrupt ticket file whose frontmatter rules it out no longer blocks
attribution. A corrupt file that could be the worker's claim still does.

The rest of the server's CPU in that window was agent-driven. Every kicked sync pass waits on
`git` subprocesses, and `claim_gate::reconcile` parses every ticket on each pass (HS2-H80D6P). No
fixed-interval loop ran while the UI idled. The log's other slow-request warnings are long polls
counted against the 100 ms API budget (HS2-PHTZ5Y).

### Cached claim attribution (HS2-J5AG96)

Re-measured on 2026-12-09. The maintainer's running server was not yet a measurement of
HS2-MWZWGZ: its local-host-snapshot binary still had the old lookup, and its log still showed the
claude-activity route at about 480-1,000 ms. So the HS2-MWZWGZ lookup was timed directly, using a
temporary benchmark that was not committed. The store was synthetic: 6,500 tickets, 12 live
claims and roughly 3 KiB bodies. The build was release, which the local host prefers. The machine
was under agent load, with a load average of 7 to 17. Each figure is from 30 lookups.

| Lookup on 6,500 tickets (release)             | p50        | p90        |
| --------------------------------------------- | ---------- | ---------- |
| HS2-MWZWGZ frontmatter walk (three runs)      | 102-236 ms | 110-257 ms |
| Ticket tree listing only                      | 16-41 ms   | 17-45 ms   |
| Listing plus `stat` of every file             | 27-60 ms   | 29-64 ms   |
| `ClaimCandidateCache`, warm (0 files re-read) | 52 ms      | 78 ms      |
| `ClaimCandidateCache`, first lookup           | 270 ms     | —          |

The walk stayed over the 100 ms route budget, because it opens every file. The cached lookup
fell under it. The cached row comes from the same run as the walk's 236 ms and 257 ms, the
run with the highest load.

`hotsheet_ticketing::ClaimCandidateCache` follows the corrupt-ticket cache (HS2-KYSBT2) instead
of trusting watcher events. Every lookup lists and `stat`s the ticket tree and re-reads only
files whose size, modification time, inode or change time moved. A file observed within 2 s of
its last modification is re-read next time. The cache is therefore never staler than the disk,
including after claims by other processes, `git pull`s, edits made while the server was down,
and missed watcher events.

The cached facts depend only on a file's bytes, never on which workers ask:

- a plain non-started status;
- a healthy parsed ticket;
- a corrupt file's plain `claimed_by`.

So the answer is the same as `FsStore::started_tickets_claimed_by`. A read failure is never
cached and still makes the answer ambiguous.

Each hosted store entry, including the primary, keeps one cache. The claude-activity and Claude
transcript usage paths use it through `usage_target_for_checkout`, and client AI turns use it in
`permissions.rs`. A store opened only from a path keeps the uncached walk. A watcher-maintained
set could reach about 0 ms, but it would trust events that the project already declined to trust
for corrupt tickets. The stat walk meets the budget, so no watcher set was built.

### Sync-pass claim reconciliation (HS2-H80D6P)

`claim_gate::reconcile` runs after every sync pass that pulls. It used the strict
`FsStore::list_tickets`, which parsed every ticket. One corrupt file made the whole pass fail, and
the sync loop ignored the error. Now `FsStore::list_tickets_prefiltered` hands each file's complete
frontmatter to a predicate. It parses only tickets that may hold this host's live claim:

- For a bound store, a ticket needs a holder, this host as `claim_host`, and an unexpired lease.
- For an unbound store, a ticket needs a holder and a mention of this host in its claim history.

A file with an escape sequence or a non-plain value is always parsed. A corrupt possible claim is
skipped and returned in `Reconciled::skipped`, and the sync loop logs it. The rest of the store is
still reconciled.

Measured 2026-12-09 with a temporary test, in a debug build on a synthetic store of 6,500 tickets.
Each ticket had a body of about 2 KB and a three-event claim history from this host. 22 tickets
were still claimed. The machine's load average was about 7 from other agents.

| Pass                      | Tickets parsed | Time (3 rounds) |
| ------------------------- | -------------- | --------------- |
| Before: `list_tickets`    | 6,500          | 1,006-1,033 ms  |
| After: bound pre-filter   | 11             | 183-209 ms      |
| After: unbound pre-filter | 22             | 180-194 ms      |

What remains is one open and one read per file. The tests `hs2_h80d6p_*` in
`crates/hotsheet-ticketing/src/claim_gate_tests.rs` cover the pre-filter matrix, a corrupt file,
long frontmatter, and bound and unbound passes.

## Rollout criteria

First reduce the measured ticket and terminal rendering cost and capture
equivalent before/after wide and narrow traces. Next prototype a single
dedicated change-stream worker behind a test-only switch. Exercise at least
two active projects, sustained AI output, out-of-order and repeated events,
disconnect/reconnect, cancellation during project closure, and worker crash
recovery. Compare click-to-paint latency, >50 ms main-thread tasks, event
delivery lag, and retained memory against the baseline. Expand to a
per-project or search worker only if that comparison isolates a remaining
main-thread processing bottleneck.

The rendering follow-ups are `HS2-KCXMAT` (ticket list) and `HS2-9B8QHF`
(terminal tab). The shared-worker experiment is `HS2-SH9179`, sequenced
after both rendering investigations.

## Shared change-stream worker prototype

> **2026-12-20 (HS2-S17XGB):** the web client no longer runs the legacy change
> stream, so the dedicated worker, its host, runtime and protocol described
> below were removed. The SharedWorker (`change-stream-shared-hub.ts`) now
> relays only real-time channel sockets, and `hotsheet.change-stream-worker`
> gates only that cross-tab channel sharing (docs/40 §40.20, §40.21). The rest
> of this section records the prototype and its measurements.

`HS2-SH9179` adds an opt-in dedicated worker that owns every open project's
change transport. It is off by default. Set the local setting
`hotsheet.change-stream-worker` to `true` in the browser's `localStorage`,
then reload, to use it.

- **Split.** `project-change-poll.ts` is now a _transport_ (handshake,
  WebSocket, JSON validation, cursor gap/repeat checks, long-poll replay,
  and backoff) feeding a _consumer_ (resync, events, refresh barrier, and
  refresh). The default main-thread stream composes both, unchanged.
- **Worker.** `change-stream.worker.ts` runs one transport per project.
  Each project has a bounded delivery queue with one delivery in flight.
  Adjacent event pages coalesce while the main thread is busy. Past
  1,000 queued events, the queue collapses into one overflow page, which
  reconciles from the server. Only change events cross the boundary, never
  ticket collections.
- **Host.** `change-stream-worker-host.ts` applies each delivery through
  the same consumer and acknowledges it. Every subscription carries a
  generation token, and closing a project aborts its transport. The host
  falls back to the main-thread stream on a protocol-version mismatch, a
  missing `ready`, or an unavailable worker. A crashed worker restarts with
  bounded backoff and replays each project from its last applied cursor,
  dropping repeated events. More than three crashes within a minute fall
  back for the rest of the session.
- **Client build relay.** The worker owns the change bridge socket, so it
  relays the bridge's `client_build` announcement (`HS2-KPJWBK`) as a
  `{ type: 'client-build', version: 1, build }` message (`HS2-WHW3M1`).
  It posts after `ready` and only when the build changes; the SharedWorker
  hub remembers the latest build for tabs that connect later. The message is
  additive, so the worker protocol stays 1: an older page ignores it, and a
  page ignores a relay of another version without falling back.

`npm run profile:ui:worker` repeated the `HS2-WDTN3W` scenario with the worker
on. A loopback test server delivered the synthetic events to the worker via
held change-mux polls (HS2-Y4H9AF). HS2-KDMHCQ removed it when
`providers.spec.ts` moved its change events to the project channels: the change
mux it fed retires with the legacy change stream (docs/40 §40.21), and
`npm run profile:worker:real` below profiles the worker against a real server.
Its last run on one build and machine gave:

| `ai-stream` window (30 AI events) | Before | Main thread after | Worker |
| --------------------------------- | -----: | ----------------: | -----: |
| Desktop renderer task time        | 180 ms |            189 ms |  92 ms |
| Desktop JavaScript function time  |  77 ms |             86 ms |  23 ms |
| Narrow renderer task time         | 152 ms |            150 ms | 118 ms |
| Narrow JavaScript function time   |  83 ms |             75 ms |  31 ms |
| Desktop p95 click-to-paint, all   |  81 ms |             82 ms |  76 ms |
| Narrow p95 click-to-paint, all    |  86 ms |             85 ms |  79 ms |

Main-thread JavaScript time during the AI stream fell by about 60–70% and
renderer task time by 22–49%; p95 click-to-paint did not regress. The worker's narrow `ai-stream`
wall time rose to 3.5 s. In this fixture the worker's socket upgrade is
refused, so events wait for the next long-poll window. This measures
fixture delivery lag, not the real WebSocket path. `HS2-9XF60G` covers crash restart with cursor replay,
the crash-loop fallback, and the skew fallback in real-browser tests
(`clients/web/tests/change-stream-worker.spec.ts`).

### Real-server profile and default-on decision

`npm run profile:worker:real` (`clients/web/scripts/change-stream-worker-profile.mjs`,
`HS2-MH5PWD`) builds the production client and local host, supervises a real
machine server under an isolated `HOTSHEET_HOME`, and opens two projects in
Chromium at 1440×900. It alternates main-thread and worker runs. Each run
writes 40 visible-project tickets through the server while the background
project receives 40 more. It then switches project tabs 30 times while both
projects keep receiving writes. It reports:

- delivery lag, from the server write to the rendered row;
- click-to-paint, from Event Timing;
- heap after a forced GC, for the page and the worker isolate.

Both modes stayed on real WebSockets; each made only its four startup long
polls. One run on the same build and machine gave:

| Metric (two runs per mode)         |  Main thread |       Worker |
| ---------------------------------- | -----------: | -----------: |
| Delivery lag p50                   |   255–280 ms |   294–332 ms |
| Delivery lag p95                   |   409–416 ms |   457–481 ms |
| Click-to-paint p95                 |     72–96 ms |        80 ms |
| GC heap after load (page + worker) | 10.4–11.3 MB | 11.3–12.2 MB |
| Worker isolate heap                |            — |      0.36 MB |

Server writes dominate delivery lag in both modes. The worker added about
40–50 ms of delivery lag and about 0.9 MB of heap. Click-to-paint showed no
consistent difference. At realistic two-project load, the main thread is not
the bottleneck the worker was meant to relieve. **Decision:** the worker stays
off by default (opt in with `hotsheet.change-stream-worker`). Revisit only if a
profile of heavier concurrent AI output shows main-thread change processing
dominating click-to-paint.

### Cross-tab SharedWorker measurement (HS2-NP7R42)

When the worker setting is enabled, supported browsers now use a SharedWorker
across same-origin tabs. Two Chromium pages opening the same project through a
real SharedWorker and a local bridge fixture held **one browser WebSocket**;
each tab received only its own client-tagged events, and closing one tab left
the other's stream open. The long-poll fallback similarly used one version 2
browser request for both tabs, with separate per-tab answers. The dedicated
worker mode would use one socket or long poll per tab. Client ids remain
separate at the bridge, so presence does not become one shared tab.

The real-server profile script now counts `shared_worker` targets and their
heap. A short sanity run (two visible changes and two tab clicks in each of
two runs per mode) found one 0.37–0.45 MB SharedWorker isolate and no
long-poll fallback. Its worker delivery-lag p95 was 124–126 ms versus
73–98 ms on the main thread; click-to-paint p95 was 56–88 ms versus
48–80 ms. The tiny sample does not establish a latency benefit and did not
exercise two real app tabs. The measurable cross-tab benefit is connection
count under the per-origin HTTP/1.1 cap; the existing default-off worker
setting remains the adoption gate. Unsupported SharedWorker contexts keep
the dedicated worker path.
