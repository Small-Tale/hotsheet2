# Manual Test Plan

Only behavior that cannot yet be exercised reliably in automated CI belongs here.
When automation lands, remove the manual-only step and record it below.

## Current manual checks

### Bounded sync repair (HS2-XJC62Z)

On the rebuilt real application with synthetic divergent Git stores, inspect the
Repair Sync action and its busy and unresolved-conflict states at wide, medium,
narrow, and wide again in both schemes. Check readable copy, wrapping actions,
keyboard focus and visible focus rings. Confirm the action is unavailable to a
remote device without host access and absent during unfinished integration or
history recovery. Automated CLI/server/browser behavior is in
`clients/web/tests/sync-repair.spec.ts`; these checks cover visual judgment.

### Workers workspace (HS2-E9SR7R)

With a rebuilt client and synthetic tickets, open Workers at wide, medium, and
narrow widths, then return to wide. Confirm the integrator is first, background
agents follow their parent, each column retains its scroll position, and phone
columns page with a visible next-column peek. Activate two tickets with the same
slug in different sources and confirm each opens its own inspector. Check offered,
working, planned, handoff, remote CI, disconnected, idle, and zero-worker states;
an unavailable external source must show unknown coverage. Observe an idle minute:
the cursor long poll remains held without fixed-interval requests. Interrupt the
connection and verify bounded reconnect and cursor replay.
The HS2-1Z3T0Z browser slice now automates real-server worker-first registration,
integrator join, a late worker, and exact worker-card count in Chromium and WebKit.
Its wider independent-session lifecycle, connection failure, and real-app visual
inspection remain in this manual plan until observed and recorded on the ticket.

### GitHub webhook reachability (HS2-SGQ183)

1. With synthetic repository issues, configure a GitHub source and link it to a
   checkout. Store a distinct random webhook secret with `hotsheet-cli key set`,
   then run `hotsheet-cli github-webhook-setup` and repeat
   `PUT /providers/{connection_id}/webhook` with that same key reference. Confirm
   the shared configuration stays identical and `configured` is true.
2. Configure the repository webhook with the returned path, JSON body, secret,
   and only `issues` plus `issue_comment` events through a reachable HTTPS ingress.
   Before delivery, `active` must be false. Edit an issue and verify one cursor
   advance, an authoritative ticket refresh, and `active` true.
3. Redeliver the same GUID from GitHub's Recent Deliveries. Confirm no second
   cursor advance. Rotate the local webhook key value under the same reference;
   confirm `watch` becomes false until a newly signed delivery succeeds. Disable
   the source, send a signed delivery from another
   repository, and send an invalid signature: each must leave the cursor fixed.
4. Interrupt ingress, edit the synthetic issue, restore ingress, and manually
   redeliver the failed delivery. Confirm normal refresh or explicit replay
   overflow/full reconciliation. Check the client has zero idle network requests
   beyond its held WebSocket or long-poll request and uses bounded reconnect delay.
   Do not use customer issue content or live credentials in recorded evidence.

### Ticket follow-up links (HS2-2Z11A5, HS2-MCGCPQ, HS2-NXSMC7)

For HS2-2Z11A5, create a synthetic source ticket and use its context action to
create a follow-up in the shared composer. Inspect Code Review at wide, medium,
and narrow widths, then return to wide: the count and qualified target link must
remain readable and open the target. Remove the target in an isolated test store
and confirm the source still opens with a missing-target diagnostic. Repeat with
an external source ticket and confirm the unsupported relation write is explicit.
For HS2-MCGCPQ, open a synthetic Git ticket's Code Review tab and use the
Follow-Ups action "Link Existing Ticket as Follow-Up…". Search another project's
ticket, link it, link it again (expect the "already a follow-up" notice and one
row), and check the dialog at wide, medium, and narrow widths. On a GitHub, Jira,
or GitLab ticket, confirm the action is disabled and its tooltip names the provider.
For HS2-NXSMC7, repeat the link from the modal reader's Code Review tab and from a
linked reader opened from a follow-up row. Confirm the dialog opens above the reader,
Escape closes only the dialog, and the new row appears in that reader.

### Ticket blockers (HS2-CHH28E, HS2-15PE59)

For HS2-CHH28E, open a synthetic Git ticket's Info tab and use Blocked By's
"Add Blocker…" to add a same-project ticket, then try the reverse dependency from
the blocker (expect the dependency-cycle refusal in the dialog). Remove the blocker
from its row, and check the section and dialog at wide, medium, and narrow widths.
On a GitHub or GitLab ticket, confirm the action is disabled and its tooltip names
the provider. For HS2-15PE59, repeat the add and remove from the modal reader's Info tab
and from a linked reader opened from the blocker row. Confirm the dialog opens above
the reader and the change shows in that reader.

### Minimized reader drafts (HS2-Q8WF64)

For HS2-Q8WF64 in the packaged desktop app, open a synthetic ticket's reader, start a
note and a feedback reply, and press Minimize; confirm ⌘M still minimizes the window while
⌥⇧⌘M minimizes the reader. Quit and relaunch the app, then restore the ticket from the
floating control and confirm the note and reply text return. Repeat with VoiceOver to hear
the control's name, its draft indicator, and the list's Restore All and Close All.

### Reader draft focus through resizing (HS2-D10DF6)

For HS2-D10DF6, start a new note in the reader and select part of the draft. Without
leaving the field, resize from 1280 to 390 and back to 1280 pixels before the idle save.
Confirm the draft stays focused, the selection survives, and no note appears. Move focus
outside the composer to finish it once. Repeat in a linked reader and finish with Add Note.

### Phone reader drafts and cross-project links (HS2-SWSSGB)

For HS2-SWSSGB, type a new note in a synthetic phone reader and scroll to the bottom.
Press a cross-project ticket link and release away from it. Confirm the draft stays open.
Activate the link once, then return and confirm the note appears once on the original ticket.
Repeat with keyboard focus and Enter on the link.

### Minimized new-ticket composer (HS2-3JR0ZH)

For HS2-3JR0ZH, start a synthetic new ticket with a title, details, and a staged file, press
the composer's Minimize, then quit and relaunch; restore _New ticket: <title>_ from the same
control and confirm every field and the staged file return before creating it.

### Minimized AI prompt accessibility (HS2-Y1MACR)

For HS2-Y1MACR, minimize a synthetic AI question and a permission request from their popup
headers. With VoiceOver, confirm Minimize is announced and focus lands on the Minimized control,
which reads each prompt with _Needs answer_. Restore each and answer it.

### Packaged macOS Tauri host (HS2-5R706Q)

For the macOS Tauri host (HS2-5R706Q), build the `.app` with
`npm run desktop:build` from `clients/web` using a Developer ID identity.
Launch a fresh signed copy, approve the first Keychain access if requested,
open and create a synthetic Git ticket project, then resize the actual app
window wide → medium → narrow → wide. Verify the server remains registered
after the window closes, the temporary client discovery entry disappears,
and a reopened window reconnects. For HS2-RKZKX7, change General's Show loading
activity setting, quit the native application, relaunch twice, and confirm both
project tabs and the setting return even when the bridge port changes. Repeat
with a second isolated app-data profile and confirm profiles do not import each
other's preferences. Previously abandoned random-port origins may need a one-time
project reopen. For HS2-791W19, stage a synthetic file in New ticket and another in
Not working, quit, relaunch, and confirm both files return with their contents; remove
one, create the ticket, and confirm the app-data `draft-files-v2` directory has no `.draft` records.
Validate codesign, notarization, and
Gatekeeper with [the desktop guide](tauri-desktop.md).

For HS2-SM36RV, check the three executables under `Contents/Resources/ticket-sources`
and, for HS2-FDNC72, `Contents/Resources/ai-drives/ai-drive/bin/hs-ai-drive`
and, for HS2-4JVJEV, `Contents/Resources/notifiers/notifiers/bin/hs-notifier`
and, for HS2-EPAEFN, `Contents/Resources/claim-backends/claim-backends/bin/hs-claim-backend`
in a fresh signed bundle. Each must use the app's Developer ID team and hardened runtime.
In an isolated synthetic project, verify that every package requires explicit digest
approval before its JSON and Protobuf conformance checks succeed.

### Speech through the approved notifiers package (HS2-4JVJEV, HS2-TKPXFP)

Automated tests never speak aloud. On each desktop platform, start from a synthetic
home with a `speak` channel:

1. Run `notify channel test <channel>` before approval, and listen to it speak once.
2. Approve the packaged plugin in the Mac app by trusting `Resources/notifiers/notifiers`,
   or headlessly:

   ```sh
   hotsheet-cli plugin install <prefix>/share/hotsheet2/notifiers/notifiers --yes
   ```

3. Test the channel again.

The approved package must speak exactly once, with the same voice and delivery record,
and `plugin-data/notifiers` must appear. Use macOS `say`, a Linux X11 or Wayland
session with speech-dispatcher or espeak, and Windows SAPI.

### Desktop close and quit with a pending composer draft (HS2-E0H7S0, HS2-Y4KA47)

For HS2-E0H7S0 / HS2-Y4KA47, use an isolated native profile and synthetic Unicode
composer text exceeding 64 KiB. With a storage write held, close the actual titlebar
window and separately use the OS Quit menu: the app and bridge must remain alive
until the newest captured revision is durable. Repeat close/quit while waiting;
release the write and relaunch on a different bridge port to verify exact text.
Repeat with a failed write: the notice must leave the app open and editable, ordinary
preferences must still save, and a later close must retry the retained draft. Native
public-API event harnesses supplement this manual OS/titlebar check; they do not prove
signed packaging, accessibility interaction, or OS menu/Apple-event delivery.

### Independent integrator handoff routes (HS2-J81Y9W, HS2-AJ7FJY)

For continuous-loop acceptance (HS2-76VMYG), preflight the actual CLI's `coordination
--help` and use the integrator's verified current executable if the installed CLI
is older. On one disposable code project/shared synthetic source, start a Claude
worker without a slug, then the Codex integrator; repeat in the reverse order. Verify
availability appears, an exact structured assignment wakes only its intended worker,
the actual ticket claim is held before code changes, and handoff/release returns the
worker to a second fresh worktree without waiting for the first ticket's CI.
Assign a findings-only synthetic ticket while that first code ticket remains in CI.
Have the worker record a regular `## Findings handoff` note with evidence, release
its claim, and hand off the note id. Confirm the integrator verifies the exact note,
claims and completes the ticket, and resolves the mailbox without a code commit,
push, or CI phase. Stop and resume during `verifying`, then confirm the same note
and session-fenced transition can finish safely (HS2-A1F615).
Confirm a released, expired, or replacement-owner integrator claim cannot replay
`verifying`, including a lease that expired earlier in the same second, and an activity note with a findings heading cannot serve as evidence.

Stop and resume the integrator while a handoff is pending; verify it discovers the
durable commit even if the prompt cue was lost or unconfirmed. End an idle worker,
observe stale availability, and confirm no in-progress ticket is silently reassigned.
Record an inspection note before explicit recovery. Distinguish blockers, active
claims (including outside Up Next), pending CI, uncovered sources, and true exhaustion.
Verify a stopped run wakes active CLI waits and each final exit withdraws availability.
Do not claim an ended independent app turn automatically resumes.

Use disposable code worktrees, a shared synthetic ticket store, and separate Codex
and Claude sessions. In each assignment, name the exact integrator recipient and
return route. For a Hot Sheet terminal route, verify its live connection advertises
`message`, then have the worker write its handoff, release its claim, and send only
the ticket slug through the CLI. Confirm the integrator reads the durable ticket
before integration. An unconfirmed receipt must be reported as unconfirmed.

Repeat with no addressable terminal (including an independent Codex Work/app
session) and with a stopped terminal. Verify the worker preserves its handoff,
releases its claim, and reports the need to resume the integrator and relay the
slug. Confirm no automatic wake or monitoring is claimed and no timer polls the
queue. Native parent-channel delivery applies only inside the same tool agent tree.

### Three-role connected rollout (HS2-7E5R4A, HS2-K1QNGC)

On an independent disposable project and synthetic ticket store, verify the
headless `setup codex`/`setup claude` and graphical setup/refresh paths expose the
same dispatcher, integrator and worker skills. Start the three roles in different
orders with the same capability-checked CLI. Have the integrator explicitly
publish a safe base and enable dispatcher authority only after all participants
upgrade. Confirm the integrator can no longer reserve, the dispatcher can reserve
two non-overlapping scoped tickets, and a released handoff frees a worker for a
new assignment while the integrator remains busy on the first. Use distinct owned
browser fixture ports for concurrent workers. Confirm stale base, open dependency,
unavailable source, expired role generation and no live dispatcher each report a
specific blocker. Reviewed shared document sections may run concurrently only
after the integrator's schema-five publication. End and restart the dispatcher;
the durable backlog and old source worktrees must remain available without a
chat cue. HS2-K1QNGC recorded this connected pilot on 2026-12-09; HS2-H86J3G owns the measured throughput result;
automated role/setup checks in HS2-7E5R4A do not substitute for it.

### Multi-collaborator attachment compaction recovery (HS2-RFJ1GN)

On disposable dedicated Git ticket stores with a shared bare remote and synthetic
attachments, have two machines or processes hold separate checkouts. Execute
compaction from project statistics on one, then confirm the second cannot push its
stale branch. Have each collaborator preserve local work, restore to the exact remote
head, run `hotsheet checkout compact <source> <project> --recover`, and resume writes.
Keep the mirror backup until both confirm recovery. No real shared store is rewritten.

### Guided unpublished attachment repair (HS2-VYPTN0)

Use a disposable dedicated Git ticket store, synthetic attachment revisions, and
an LFS-capable bare test remote with a recorded published tip. Reject a normal
push on the Git file-size limit. In the local application, open **Review
Attachment Repair** from the ticket-store sync banner. Choose a new absolute
mirror backup path and review the exact attachment names, sizes, and digests.
Cancel once and verify the store and backup path are unchanged. Reopen, review,
confirm that the remote and collaborators can use Git LFS, and apply. Verify
that a normal sync advances the published tip by fast-forward, the mirror still
has both original revisions, and a fresh clone materializes the same payloads.

Repeat with a non-LFS transport and then with a remote ref change after review.
Each refusal must leave the local and published refs and attachment bytes
unchanged. Inspect the dialog and banner at wide, intermediate, and narrow
widths and after returning to wide. Check that long backup and attachment paths
wrap inside the dialog and that the active action and error state remain
reachable by keyboard. Use the same synthetic stores for the headless workflow.

### Stale main CI re-check against real GitHub (HS2-7PSBHQ)

With `gh auth status` signed in and a project whose `ci-status.json` holds a
`main` run reported `in_progress` more than 6 hours ago (report one with
`hotsheet-cli ci report --status in_progress` and a real finished run's
40-character `--sha`, `--run-url`, `--workflow`, `--branch main`, then stop the
server and set its `reported_at_ms` back), restart the server. Within a few
minutes the run's real verdict shows (no chip for a pass, `CI failed` for a
failure) with no further report; until then no chip shows for it (HS2-D3JJ49).
Then report another stale run without a token available and confirm no chip
or row ever shows for it and `hotsheet-cli live-state` lists no `ci_runs`.

### Unverifiable and several main CI runs against real GitHub (HS2-D3JJ49)

With `gh auth status` signed in, push a commit that starts two workflows and
report each run with `hotsheet-cli ci report --status in_progress` (its
40-character `--sha`, `--run-url`, `--workflow`, `--branch main`). After the
watch reads both runs, the sidebar shows one chip per run, named by workflow,
each ticking. Turn the network off
for a few minutes: both chips stay, their titles end `provider unreachable,
retrying`; turn it back on and the titles return to normal, then each chip
turns into its verdict. Right-click one chip, choose Clear CI Status, and
confirm only that chip goes. Report a failed run without `--run-url`, press Tab
until the "…" button after its badge is focused (HS2-CZ0NY7), press Enter,
choose Clear CI Status, and confirm the badge goes and focus stays on "…" or
leaves with it when no passive run is left. Also report an active run from a provider Hot Sheet
cannot query. Confirm there is no chip or row at the next live snapshot. Report
its finished outcome and confirm the expanded section now shows the result.
For a provider outage before the first successful read, confirm the run stays
hidden until the first observation.

### Launched-agent sandbox recovery (HS2-DVZXSD)

Launch Claude Code and Codex for a project whose ticket store is the sibling
`<repo>.hs2` directory. If the command sandbox denies `hotsheet-cli ls
--up-next` with `Operation not permitted (os error 1)`, confirm the agent
reads and updates the same synthetic test ticket through configured
`hotsheet_*` MCP tools, preserving its claim and actor. On a host where the
sandbox denies Chromium or WebKit startup with EPERM or a mach-port error,
confirm the agent requests approved unsandboxed execution for that browser
gate and reports it blocked if approval or the browser is unavailable.

### Gallery annotation conflict (HS2-8SD6XQ, HS2-KTHP6F, HS2-MPVP8H)

With a real attachment provider, open the same image in two clients, draw distinct
annotations, save in one and finish the stale draft in the other. Confirm the second
client retains its draft, the gallery banner identifies the changed attachment,
and Retry Save sends the original revision without overwriting the first markup.
Discard Changes reloads the authoritative attachment and displays the first client's
annotation and revision. If the read fails, confirm the draft stays visible and a
second Discard Changes attempt succeeds after recovery. Draw and save another mark
using the new revision. Inspect the banner and both actions at wide, intermediate,
and phone widths, then return to wide. Check that the same flow through a linked
reader updates its owning ticket and queued navigation resumes only after recovery.

### GUI-launched MCP clients (HS2-PN848F)

Use a synthetic Git checkout whose `.mcp.json` already holds an unrelated server, and run
`hotsheet-cli bootstrap` or `setup claude` for it. Open the checkout in a GUI-launched
Claude client (Dock or Finder, not a shell) and confirm the Hot Sheet tools appear;
`ps eww` on the `hotsheet-mcp` child should show launchd's minimal `PATH`, and
`claude mcp get hotsheet` in the checkout should report `Local config` with absolute
paths. Move the `hotsheet-mcp` binary, reopen the project, and confirm the override
follows it. For a shared Codex, OpenCode, or Antigravity config, confirm setup prints the
limitation notice; a GUI-launched client then connects only if `hotsheet-mcp` is on its
PATH and it starts in the checkout. Open that checkout in the app and confirm a matching
**<Tool> May Not Start Hot Sheet Outside a Shell** banner; dismiss it, reopen the project and
confirm it stays hidden (HS2-CATASJ). Record each launch's PATH, working directory, and
result in the ticket.

### Installed AI-tool MCP setup (HS2-4PJNHM)

On macOS with Python 3.11 or later, invoke the opt-in checker from the checkout with
the binaries you want to verify. Use a Python installation outside the private home
that the checker denies to its subprocesses.

```sh
python3 scripts/verify-installed-ai-setup.py --tool codex \
  --hotsheet-cli "$(command -v hotsheet-cli)" --native "$(command -v codex)"
```

Run the same command with `--tool claude`, `--tool opencode`, or
`--tool antigravity` and the matching executable (`claude`, `opencode`, or
`agy`). It creates a synthetic checkout and repeats setup in a temporary home.
The JSON result records version, idempotence, and the native MCP observations.
Claude Code checks the local override with a minimal launch `PATH`. Codex uses
one read-only ephemeral thread. OpenCode checks the configured project through
one owned loopback listener and waits for the synthetic MCP peer.

Exit 0 means setup and the native MCP check passed. Exit 1 means a required check
failed. Antigravity returns exit 3 when setup and its CLI flags passed and workspace
MCP discovery still awaits HS2-S34DSE. The probe restricts access to temporary
files and synthetic metadata. Live launch, provider turns and session push use the
separate, dedicated-test-account checks in HS2-4PJNHM.

### AI CLI compatibility matrix (HS2-4PJNHM)

After installing or upgrading Claude Code, Codex, OpenCode or Antigravity, build the CLI
(`cargo build -p hotsheet-cli`) and run from the checkout:

```sh
node scripts/ai-cli-matrix.mjs --python "$(command -v python3.13)"          # offline rows
node scripts/ai-cli-matrix.mjs --live --python "$(command -v python3.13)"   # plus model turns
```

Add `--tool <id>` (repeatable) to limit the tools, `--format json --out <file>` for the
machine-readable report, and `--hotsheet-cli <path>` to check another build. Without a
3.11+ Python on macOS the setup row is skipped. `--live` spends one short turn per drive
row with the CLI's current sign-in; use a dedicated test account where possible.
`HOTSHEET_AI_CLI_MATRIX_<TOOL>_MODEL` overrides the explicit model (an empty value skips
`model_selection`), and `HOTSHEET_AI_CLI_MATRIX_TURN_SECS` the per-turn deadline (240 s).
The table names each tool, version and capability with `passed`, `warning`, `failed`,
`skipped`, `not_routed`, `not_installed` or `not_automated`, and exits 1 when a row
failed. Review it for machine paths before attaching it to the ticket. Terminal launch and
session push still follow the manual checks above (HS2-M1Y5GV).

### Repository setup and paging (HS2-J4WR11)

- In a project folder without Git, open Repository Status at wide and narrow widths. Initialize, enter an unavailable remote, retry with a valid remote, and confirm existing files remain untracked.
- In a repository with more than one page of changed files or commits, scroll to load the next page. Switch projects while a page loads and check that the old result does not appear. Reset after an empty page and confirm new files appear.

### Window chrome follows the pinned theme (HS2-15W35F)

On the packaged macOS desktop app with the system in Light appearance, choose App
Settings → General → Theme → Dark: the title bar and traffic-light area turn dark
at once. Quit and relaunch: the window opens dark. Choose Light while the system
is Dark, then Auto: the chrome follows the system again. Repeat in an installed
Safari web app (Add to Dock) and confirm its title bar color follows the same
choices. Automated coverage asserts the meta contents and the mocked Tauri call
only; the native rendering needs this check.

### Standby hides the cursor in the desktop app (HS2-1RGBCT)

On the packaged macOS desktop app (a release build: debug builds lack the command's
permission), click the moon in the sidebar rail and keep the mouse still: the cursor must
disappear at once, without moving. Nudge the mouse a few pixels: it stays hidden. Move it
an inch: it shows, and standby stays up. Rest 3 seconds without moving: it disappears again.
Press a key: standby exits and the cursor shows over the app on the next move. Repeat with
idle entry. Then repeat the moon click in Safari and in Chrome and note whether the cursor
hides before the first move (Safari may keep it until the pointer moves; Chrome should hide
it at once). Automated coverage asserts the CSS rule and the mocked shell requests only; the
real cursor needs this check.

### Desktop window stops at the AppShell floor (HS2-Z2ZZ40)

On the packaged macOS desktop app, open a project at a desktop width (1280). Drag the window's
bottom edge up as far as it goes: the frame stops at 632 pt, so the web content below the title
bar is exactly 600 CSS px. The Project sidebar footer (open/up next/active counts), its page
dots and the floating Drive control are fully visible. Narrow the window as far as it goes: it
stops at 360 wide in the phone layout, still 600 tall. Widen it back to 1280: the desktop layout
returns. To read the numbers, ask System Events for the window's size and for the size of
`scroll area 1 of group 1 of group 1 of window 1` (the web content). Verified on macOS 27.2.1
on 2026-12-09 with an isolated home: requested 1280×300, 1100×300, 360×300 and 200×200 frames,
and a drag of the bottom edge, all stopped at a 632 pt frame with 600 px of content.

### Desktop app recovers from a dead local bridge (HS2-37Y34R)

On the packaged macOS desktop app, open a project. Find the app's Node bridge (the
`node … local-host.mjs` child of the Hot Sheet 2 process, for example with Activity
Monitor's process tree) and force-quit only that process. Within a few seconds the
window reloads on the same address, the project reappears, and the title stays
"Hot Sheet 2". Repeat twice to exercise all three quick retries. Force-quit the next
bridge to enter the 30-second retry delay. The title reads "Hot Sheet 2 — local bridge
stopped, retrying (quit and reopen to restart now)" and returns to "Hot Sheet 2" after
the window reloads successfully. Finally, quit the app normally and confirm no bridge
is relaunched and no `node … local-host.mjs` process remains.

Verified on macOS 27.2.1 arm64 with an isolated unsigned package at
`92c3b0ff5552bd65cfd05f6bc60a2e22b891b87a` (HS2-R9W17E). The native webview
reopened the synthetic project and read its ticket in the same window and origin
after all four bridge exits. The slow-retry notice appeared and cleared, and
normal quit stopped the final bridge without starting another.

### Open page survives a host restart (HS2-6DPA11)

Run the web client from a dev host (`npm run dev` in `clients/web`) or the production
local host, open a local project in a browser, and start a terminal in it. Stop only the
host process (the detached server keeps running) and start it again on the same port.
Without reloading, within a few seconds the project's tab reads its tickets again, the
terminal reattaches with its earlier output, and the browser's network log shows one
`POST /__hotsheet/projects/open` for the project followed by successful project reads
instead of repeated 404 "Project session is not open." answers. Then rename the project
folder and restart the host again: one toast says "Could not reconnect <project> after the
host restarted", no further toast appears while it keeps failing, and restoring the
folder name lets the next retry reconnect the tab.

With a paired remote server, open one of its projects as a remote tab and restart the
host the same way (HS2-NEABX6). Without reloading, the tab leaves "Reconnecting", the
network log shows one `POST /__hotsheet/remotes/<binding>/projects/<checkout>/open` and no
`/__hotsheet/projects/open`, and its tickets read again. No pairing or approval prompt
appears.

### Update AI Tool Files on Open (HS2-K99RB5)

Automated server, CLI and unit tests cover the modes, the card answers and the scope moves. Check the real app once per release with a scratch project whose managed setup is stale (edit a line inside a `hotsheet:` managed block of its `AGENTS.md`):

1. Project Settings › Project guidance: **Update AI Tool Files on Open** reads Automatically with the Built-in default chip. Choose Ask First; the chip reads All projects on this machine.
2. Reopen the project (close its tab and open it again). A permission card headed Hot Sheet · AI tool setup lists the files, offers Allow and Deny only, and shows no automatic countdown. `AGENTS.md` is unchanged.
3. Reopen again: still one card. Deny: the file stays unchanged, and reopening asks nothing.
4. Move the chip to Only on this machine and choose Never: reopening asks nothing and writes nothing. Reset the chip: Ask First (all projects) applies again and the next reopen asks.
5. Allow: the managed block is current, user text outside it is kept, and the next reopen asks nothing.
6. Choose Automatically while a card waits: the card leaves Pending.
7. Headless: `hotsheet-cli settings get ai_setup.refresh_on_open`, `setup --refresh --on-open --project <root>` (lists the pending files under Ask) and `setup --refresh --project <root>` (applies).

### Customized guidance section merge (HS2-762WT3)

Automated plugin and CLI tests cover the merge transitions. Once per release, check a scratch project with a real ai-playbook upgrade:

1. In `AGENTS.md`, edit the heading line of an older managed section (for example, install an earlier `sandbox-recovery` v1 body and rename its `##` heading).
2. Run `hotsheet-cli guidance --project <root> apply`. It prints "Notice: Merged automatically: guidance section …". The section has the new `v=`, keeps your heading, and the text outside the section is unchanged.
3. Edit a line that the new version also rewrote, then reinstall the older marker. Apply prints a "was not applied" notice, the file is unchanged, and Project guidance shows the review notice.
4. Run `guidance merge --section <name>` and read `yours`, `new` and the marked `proposed` text.
5. Save a hand-resolved file with `--result-file` and `--expected-sha256` from step 4. Apply again: nothing changes.
6. Run `--use-new`. The section matches the bundled text.

### Refused instant-apply Settings saves (HS2-Q9PNG0)

In an isolated project, make the Settings service refuse a save under Project
Settings → Terminals and Project Settings → General. Toggle Terminal History or
Automatic Grouping. The switch returns to its previous value, one toast names
the failed action, and the server reason remains beside the switch after the
toast closes. Check wide, medium and narrow layouts, then return to wide. Allow
the save, retry, and reload to check the confirmed choice. A failed read in
either section shows its reason beside the switch.

### Refused AI defaults saves (HS2-EK5W6H)

In an isolated project, make the AI settings service refuse a save under Project
Settings → AI Tools. Choose another default provider. Confirm the previous
choice, one failure toast, and the reason in the panel after the toast closes
and after refreshing the settings. Resize from wide through medium and narrow
back to wide. Allow the save, retry, and reload to check the saved provider.

### WebKit list scroll after ticket mutation (HS2-KTXBK2)

At wide and phone widths, scroll a long ticket list deep into its rows, change a
visible ticket's status, and confirm the same nearby rows remain readable without
a flash to the top. Review the before/after captures attached to HS2-KTXBK2 for
clipping, row alignment, and any unexpected jump. The browser regression asserts
the scroll offsets; this visual review checks the rendered transition.

### Ticket row menu from the keyboard in the Mac app (HS2-QF2D1F)

In the Mac app (WKWebView), Tab to a ticket row in List View, in Columns View and in a milestone
lane, and press Shift+F10, then the context-menu key on a keyboard that has one. Confirm one menu
opens below the row at its leading edge, the row is selected, arrow keys move through the commands,
and Escape returns focus to the row. Repeat once in Chromium. The browser regression covers Chromium
and WebKit; this checks the native WebView and a physical context-menu key.

### Other context menus from the keyboard in the Mac app (HS2-PR3HXJ)

In the Mac app, focus each of these and press Shift+F10: an attachment row's file name, a media chip,
a ticket group header's collapse toggle, a milestone inspector card, a saved view in the sidebar, a
custom group tab in the terminal visibility dialog, and a terminal dashboard preview tile. Confirm one
menu opens below the focused control at its leading edge (for the saved view, under its icon, not its
More Actions button; HS2-7JYX6T), and Escape returns focus to it. In a live terminal, confirm
Shift+F10 still reaches the terminal and opens no menu.

Then focus the primary control of a repository status file row and press Shift+F10. Confirm the row's
"…" menu opens once below the focused control and Escape returns focus to it (HS2-JJQNTW). On a
Settings › Commands, App Settings → Projects or Devices row, Shift+F10 opens the page's selection menu
instead (HS2-8VAEM7, HS2-622N6C, HS2-6348BN).

In the Mac app, open Project Settings → Ticket groups. Select a group with a trackpad click,
add one with Cmd-click and a range with Shift-click, then open the selection menu with a
two-finger click, a Control-click, Shift+F10 on the focused row, and the toolbar's "…". Confirm
each opens one menu for the whole selection (Merge Groups… and Delete Groups… for several),
the menu stays on screen near the window's right and bottom edges, and Escape returns focus to
the row or button (HS2-BR75V8, HS2-CK4088, HS2-D66S3D). In Safari, delete a middle row, the last
row, and a multi-selection, and merge two groups: focus lands on the next remaining row (else the
previous one), and deleting the only row leaves no ring around the whole pane (HS2-S6DZTY).

### Codex terminal MCP attribution (HS2-MRR6Z0)

CI uses fake Codex parents; this checks an installed Codex against the user's own daemon, which automated runs must not start or stop.

1. Run `hotsheet-cli setup --tool codex` (or open the project) and confirm `.codex/config.toml` lists `env_vars` with the five `HOTSHEET_*` names and no values.
2. Open two Codex terminals in one project, each with an effort selected (in-process sessions). Confirm each tab's connection icon reads connected and that closing one tab disconnects only that tab.
3. Open a third Codex terminal with no effort and no model. Hot Sheet launches it with `--no-daemon` (HS2-4J7WCV), so confirm it connects only itself and that neither earlier tab changes state.
4. In a Hot Sheet shell terminal, run your own `codex` (on the shared daemon) and trigger a permission prompt. Confirm the prompt appears in Hot Sheet without being pinned to any Codex tab, and that the shell terminal and the earlier tabs show no hook connection change (HS2-4J7WCV).

### Live AI ticket creation for a person (HS2-BZQ5V6)

Automated tests pin the `on_behalf_of` field and the guidance text; whether a live agent follows the guidance needs a real session after `hotsheet-cli setup` refreshes the skill.

1. In a Claude or Codex session in a scratch project, ask it to create two tickets for you. Confirm both show `created_by` with `role: ai` and `on_behalf_of: human` (`hotsheet-cli show <slug>`), render with bold titles and no bot glyph, and stay out of `is:ai-created`.
2. Ask the same session to implement a small ticket that needs a follow-up. Confirm the follow-up it files on its own has no `on_behalf_of` and renders as a quiet AI row.
3. Tag a person-created ticket `ux-review` with an intake automation rule enabled. Confirm the per-finding tickets the intake session creates carry `on_behalf_of: human`.

### Automation rule terminals with installed tools (HS2-NEHY0F)

Automated tests use synthetic tools; this checks that real installed tools pick up the rule's prompt.

1. In Settings › Automation, add a session rule with **Session** set to **New Terminal**, a saved AI command, and **When a New Ticket Matches** `tag:rule-terminal`. Leave **AI Tool** on Project Default.
2. Create a ticket tagged `rule-terminal`. Confirm a new AI terminal named "<command title> · <ticket slug>" appears in the drawer, the ticket is not claimed (HS2-8Y3M16), and its note says the session started in a new terminal. While the terminal is open, claim the ticket from another worker (`hotsheet-cli claim`) and confirm it succeeds; release it again.
3. Confirm the tool receives the command's prompt exactly once, including after its first-run questions (Claude: after the session reports in; Codex: after the bootstrap paste).
4. Repeat with the rule's **AI Tool** set to each other installed tool.
5. Ask the terminal's session to claim the ticket; confirm the ticket shows that session as its holder. Close the terminal and confirm the claim is released.

### Claim backends against a real Git remote (HS2-VXGJTD)

Automated tests use an isolated credential vault and no remote; this checks a real `git_ref` backend and the OS credential store.

1. In a scratch project whose Git repository has a reachable `origin`, open Settings › Claim backends and use Add Backend… with **Kind** Git Ref, **Remote** `origin`, and **Metadata Key** Keep a Key on This Machine. Confirm the row appears under This Project and the page names the key export step; confirm macOS asks for no keychain password while the list loads.
2. Use Test Backend from the row's "…" menu. Confirm **Ready** and "reachable, key present". Disconnect the network and test again: confirm **Not Ready** with the remote error and no key text anywhere on the page.
3. Bind Source… with the store's "every clone" choice. In a second clone run `hotsheet-cli resource backend list --project <clone>` and confirm the binding arrived through the store commit.
4. Run `hotsheet-cli resource backend key <id> --export` in a terminal, then use Import Key… on another machine's page with that value. Confirm Test Backend reports the key present there, and that reloading the page never shows the key.

### Remote changes settings against the real service (HS2-9DHKTF)

Automated tests use an isolated credential vault and a closed loopback endpoint; this checks the OS credential store and a real Ably app. Use the throwaway app, key and webhook from "Ably remote-change connection against the real service" below.

1. In a scratch project with a linked Git ticket store, open Settings › Remote changes. Use Add Connection… with ID `shared`, no endpoint, and the subscribe-only key as **Credential**. Confirm the row reads "credential stored · not bound" and **Not Connected**, and that macOS asks for no keychain password while the list loads.
2. Use Test Connection from the row's "…" menu: confirm "Ready". Replace Credential… with a wrong key and test again: confirm the failure names the refusal and no key text appears anywhere on the page. Replace it with the right key.
3. Bind Source…, choose the ticket store, enter the channel and confirm the suggested repository. Confirm the badge moves to **Connected** without reloading the page. Push to the ticket store's repository from another clone: within seconds the binding's "Last hint" updates and the store's tickets arrive.
4. Run `hotsheet-cli remote-change list` in a terminal and confirm it shows the same connection and binding with the credential as `stored`. Unbind, then Remove Connection…, and confirm the CLI list is empty.

### Busy-turn claim-loss notice in installed terminals (HS2-23G0Z8)

CI covers the hook process against a real server socket, and the installed Claude Code 2.1.352 and Codex 0.179.0 binaries were checked against loopback fake model APIs. This checks a whole interactive session in a Hot Sheet terminal with a real sync loss.

1. Use two clones of a scratch Git ticket store sharing one bare remote, with Hot Sheet running for the first clone. In a Claude terminal on the first clone, claim a synthetic ticket and start a long turn that runs several tool calls (for example, a loop of short `sleep 2` commands).
2. While the turn runs, claim the same ticket from the second clone with a different worker and let both sync. Confirm the ticket shows **Claim lost**, and that the Claude session, before its turn ends, says it was told its claim on that slug was lost and stops work on it. Confirm the banner is gone on the next ticket refresh after it has been told, and that no second loss prompt arrives on later sync passes.
3. Repeat with a Codex terminal after reviewing the updated hook in `/hooks`. Confirm the same mid-turn notice. Then repeat with the hook left untrusted: confirm the notice arrives when the turn ends and the banner stays until then.
4. Repeat step 2 with the session idle: confirm the notice starts a turn in that session and nowhere else, and that an unrelated terminal in the same project is never told.

### Native Codex terminal usage and halts (HS2-J14225, HS2-CYHAWB)

The server follows each Codex terminal session's own rollout under its `CODEX_HOME`. CI covers this with synthetic rollouts; this checks an installed Codex, whose rollout format is observed rather than published.

1. Open a Codex terminal in Hot Sheet, with no effort and again with an effort selected. From each session, claim one ticket and run a turn with nonzero token use. Confirm the ticket's Timeline lists the Codex model and tokens, once per response, and that a second turn adds only its own responses.
2. Release the claim from the same session. Confirm the Timeline totals do not change, because release capture skips responses the terminal already recorded.
3. Start a Codex terminal with an invalid model and send a prompt. Confirm the terminal shows the stopped-on-error notice with the provider message, and that the notice clears once a new turn starts after you switch to a valid model.
4. Keep a Codex terminal open for several minutes of turns and confirm the project's tokens per hour keeps moving, not only after the first turn (HS2-TWE913). Restart the Hot Sheet server while that terminal stays open (the broker keeps it), run another turn, and confirm its responses are recorded once and the tab still shows Codex as connected after its next permission ask (HS2-H8BZGY).
5. With your own `codex app-server` daemon running under the same `CODEX_HOME`, repeat step 1. Confirm the daemon gains no copy of the terminal's thread, for example in its thread list, because Hot Sheet no longer sends `thread/resume`.

### Codex Work claim-release usage (HS2-2K2D7E)

1. In a local Codex Work session outside Hot Sheet's Drive and terminal, claim one
   disposable ticket with the session's `HOTSHEET_WORKER_ID`. Run a turn that reports
   nonzero usage, release the claim, then select the ticket in Hot Sheet. Confirm its
   Timeline shows the model and input/output total recorded during the claim.
2. Run another turn after release and confirm it is not added to that ticket. Repeat
   with two overlapping claims; ambiguous turns must not appear on either ticket.
3. Release the same ticket again and reload the timeline. Counts must not double.
   Inspect `metrics/raw/<day>.jsonl` and logs for prompt or tool content; only numeric
   counts, model, timestamp, session/response identity, and ticket ID may be stored.
4. If Codex changes its local rollout format, confirm capture skips unrecognized
   records without assigning usage to another ticket. Existing unattributed raw
   metrics must remain unattributed.

### Active Codex Work usage (HS2-NFQ1NK)

1. In a local Codex Work session bound to a ticket store and worker, claim a ticket and run a turn. Run `hotsheet-cli metrics --refresh-codex`, open the ticket's Timeline, and confirm numeric usage appears before releasing the claim. Run another turn, renew the claim, then reopen Timeline and confirm only the new response was added.
2. Release the claim, run another turn, and refresh metrics. Confirm the post-release response is not added. Restart Hot Sheet, reopen the Timeline, and confirm the count is unchanged. Repeat with overlapping live claims and confirm ambiguous responses remain unassigned.

### Full-history grid tile resource profile (HS2-QV814W)

On a representative desktop and physical phone, create more running terminals than the
configured warm-terminal limit. Fill each with several thousand history lines, then open
the project grid and Workspace Grid. Record browser process memory and CPU at idle and
while output is streaming, first with warm terminals set to zero and then with a small
nonzero cap (for example four). Include the browser, device, history size, tile count,
cap, and sampling interval. Confirm no more than the cap have full instances, the other
tiles remain readable previews, and scrolling or opening a capped tile in the drawer is
responsive. Repeat after lowering and raising the cap. CI asserts instance counts and
handoffs; its synthetic socket load and browser memory APIs cannot give dependable
cross-browser process memory or CPU measurements.

### Development latency monitor (HS2-ZGBQ5Q)

Automation runs with `navigator.webdriver`, where the monitor is off unless opted in, so
the default-on path is checked by hand.

1. Run `npm run dev` from `clients/web` and open the app in an ordinary browser (do not
   set `localStorage['hotsheet-dev-latency']`).
2. Throttle the network in DevTools (Slow 4G) and click a ticket row. Confirm a
   warning toast appears at the bottom start, the console prints a
   `[hotsheet dev latency]` line, and the dev-server terminal prints the report and
   names `~/.hotsheet2/logs/dev-latency.jsonl`, which gains a JSON line.
3. Set `localStorage['hotsheet-dev-latency'] = 'off'`, reload, and confirm no toast or
   report appears for the same click.

### OS credential stores

1. On macOS, run `hotsheet-cli key set test-provider`, confirm it displays one hidden
   prompt (typed characters are not echoed), and confirm Keychain Access shows a
   `com.smalltale.hotsheet2` generic password. Repeat with a piped disposable value.
2. Verify `key get`, `key list`, and `key delete`, and confirm neither
   `${HOTSHEET_HOME}/keys.json` nor any settings file contains the value.
3. Repeat on Linux with a live Secret Service session. An unavailable service must fail
   closed; `HOTSHEET_API_KEY_TEST_PROVIDER` is the explicit read-only fallback.
4. On Windows, repeat set/get/list/delete and confirm the generic credential appears in
   Credential Manager under `com.smalltale.hotsheet2/machine-secrets-v1-master`. Confirm a missing
   credential is reported as absent and other Win32 failures remain visible.
5. In a disposable home, migrate two old provider entries and an old permission
   vault by opening each once. Restart a signed development server and launch the
   app. Confirm the new launch asks for at most one machine master approval.
   The first migration launch may still ask for each old item. Check that
   `machine-secrets/` contains owner-only encrypted envelopes, no token text,
   and one native `machine-secrets-v1-master` item.
   On macOS, run `npm run sign:setup:macos` from `clients/web`, then rebuild and
   relaunch the development host twice. Allow the new signing identity once and
   count Keychain prompts on the second launch and after a second rebuild.
   Confirm `codesign --display --verbose=2` reports the same certificate for
   both snapshotted server builds; a distribution-signed binary keeps its signer.
   With two paired remotes and their projects selected, rebuild with a code
   change and relaunch: expect exactly one Keychain prompt (the server). Deny it
   and confirm no further prompt appears until the server restarts; the remote
   tabs report that the remote is unavailable (HS2-5NH6E4).
6. Export the machine master to an owner-only backup outside the repository;
   rotate, restart, and confirm credentials and durable permissions still work.
   Simulate interruption after the new root is written, run `key master-resume`,
   and confirm all values survive. Remove the root, verify secrets fail closed,
   then restore the backed-up matching root and verify they return. A wrong
   backup must be rejected without changing the native item.
7. With the current backup verified, run `key master-cleanup-legacy --backup <backup>`
   and confirm the migrated per-account OS items are gone while the single machine
   master remains. Restart and confirm provider access and durable permissions still work.
8. On macOS, run `key native-items` and compare its counts with Keychain Access for the
   `com.smalltale.hotsheet2` service; confirm no prompt appears and no value is printed
   (HS2-R7Y4H0). In a disposable login keychain or account with synthetic
   `permission-rules-v3-*` items, run `key native-prune --family permission-rules-v3`
   (count only), then with `--delete`, and confirm only those items are gone. Follow
   the "Stale native items" master reset in `docs/04-core-server-cli.md` with a backup
   and confirm the master's access list names only the restoring binary afterwards.

### Encrypted remembered permissions (HS2-1S4QEX)

1. On macOS Keychain, Windows Credential Manager, and Linux Secret Service, approve a
   disposable exact command with Always. Restart the server and confirm only that
   command in the same project is auto-answered. Check the OS credential entry exists.
2. Inspect the machine-local permission JSON and lock file: owner-only file access,
   version-4 envelope, no command, path, key, or safe synopsis in plaintext. Check
   exported files and logs for the same secret string.
3. With a disposable store, lock the credential service, remove its key, and corrupt
   the ciphertext in separate runs. Confirm no remembered action is auto-approved;
   an attempted Always answer remains pending and reports an unavailable store. Restore
   the service or explicitly clear the unusable rule file before fresh approval.
4. Present a pre-v3 fingerprint-only array and its `.action-key`, restart, and confirm
   the old answers do not activate, the file becomes an empty encrypted envelope, and
   the obsolete key file is removed.
5. Open several hosted stores with existing v3 permission files. Confirm each migrates
   to v4 without losing its approvals. On the next server launch, confirm all stores
   read the same master Keychain item once; an ad hoc signed rebuild may prompt once
   again for that item. After removing the master and restarting, every existing v4
   vault must be disabled.
6. With a live server, make the vault temporarily unavailable, then restore the same
   authenticated file and credential. Reload the Settings page without restarting the
   server: persistent answers return once, while a chat answer, session answer, and
   pending request remain. Repeat with a different authenticated vault file and confirm
   only its persistent answers return (HS2-8DAA0P).
7. On a disposable macOS profile, delay Keychain approval while starting a server
   with a primary and a configured extra store. Confirm `/health` responds before
   approval, remembered permissions remain unavailable, and Allow Once still answers
   a pending request. Approve Keychain access and confirm durable rules become
   available without a server restart (HS2-Q7R2RM).
8. On a disposable macOS profile, start with slow terminal recovery and confirm
   the permission-vault Keychain request starts before recovery completes
   (HS2-XFDVE5). Repeat approval and denial, checking health remains responsive.
   Repeat on paired Macs for HS2-286111; enter passwords only in each host's
   native prompt. Do not infer real prompt timing from the synthetic loader test.

### Legacy permission discard (HS2-AFSF4X)

1. With two registered projects sharing a Git ticket store, remember a disposable approval in the old store namespace. Open one project's Settings → Permissions → Legacy Answers, inspect the source's answer count, and confirm no action text is exposed.
2. Cancel once, then discard the source's answers. Confirm neither project can auto-approve the old action, both can request fresh approval, and unrelated checkout answers remain. Retry and confirm zero answers are discarded.
3. Repeat from a terminal with `hotsheet-cli permission-discard --project <checkout-id> --source <connection-id>` for the count, then `--confirm`. Remove or damage the source vault and confirm the operation fails without granting the action.

### Permission secret suggestions (HS2-5ZRSJW)

1. Ask for approval of a disposable command such as `API_TOKEN=abc123 npm test --password=def456`.
   Start Allow for This Chat or Always and verify the review starts at Exact action.
   Use the token hint, inspect its placeholder, then remove it and verify exact matching
   returns. Use both hints, edit the expression, and confirm only after checking the scope.
2. Before confirmation, check that the request is still pending and no remembered rule
   exists. After confirmation, repeat with a changed disposable value and verify only
   the reviewed pattern is eligible to auto-approve.
3. Try quoted values, an Authorization bearer header, a URL credential and secret query
   key, and a `/secrets/` path. Check each offset highlights the intended text. Then try
   a multiline command, unmatched quote, shell pipe, dynamic expansion, and example
   values such as `demo`; these should offer no hint. Missing hints are possible: the
   classifier is intentionally conservative and is not a secret detector.
4. Inspect the popup at wide and phone widths. Verify that long actions and suggested
   spans wrap, the individual Use/Remove controls remain reachable, and no raw value
   appears in server diagnostics or exported rule metadata beyond the already reviewed
   encrypted exact action.

### Cross-device terminal sizing

**One grid for the most recently active viewer (HS2-MYFVBA).** On macOS, Linux and Windows hosts,
open the same terminal in a desktop drawer and on a phone (or a second, smaller window). Type on the
desktop: the phone's terminal shows the desktop's grid scaled down to fit, with no rows cut off at
the top. Run Clear Terminal on the desktop, type a line, and check that the phone shows the prompt,
the typed line and its echo at the top. Tap the phone's terminal and type: after about half a second
the phone refits to its own space and the desktop shows the phone's smaller grid unscaled in its
top-left corner. Alternate quickly between the devices and check the grid ends on the device you
touched last. Close the phone's tab: the desktop refits at once. Repeat with a full-screen TUI (vim,
htop) and check neither device shows a torn or shifted screen.

**Regular drawer terminal visibility (HS2-3Z0TNH).** At wide, medium, and phone widths,
start a disposable shell that continues producing output while its tab or project is hidden.
Check that its attach WebSocket closes when you leave and that the old text is visible
as soon as you return. Check that missed lines appear once, in order. Resize while the
terminal is hidden, then return and type. Verify the PTY reports the restored viewport's
grid size, and check that a passive return does not move keyboard focus into the terminal.
Switch repeatedly between the same two tabs and verify only the shown terminal attaches.

**Dashboard tile visibility (HS2-3Z0TNH).** Open a Workspace Grid with more terminals than fit,
at wide, medium, and phone widths, with output still arriving. Scroll the grid. Check in the
browser's network panel that only tiles on the page hold an open attach WebSocket. A tile
scrolled back into view shows its old content at once and the missed output once, in order.
Open the drawer on a terminal whose tile is scrolled away and check that it attaches once and
accepts typing. Hide the Workspace Grid and check that its tiles' sockets close.

**Shared local terminal control (HS2-3Z0TNH).** Open two checkouts on one local server and
leave a terminal in the background tab. A terminal question still updates its project
attention and shows the existing question. Closing the other checkout preserves control
on the remaining project. Verify the hidden viewport still has no I/O socket and the
last project closure ends the control connection.

**Reviewed remote terminal control (HS2-3Z0TNH).** On the desktop, open two checkouts on the
same reviewed remote approval and leave the drawer parked. A question from either checkout
should appear while both tabs share one Terminal control socket. Close the tab that owns the
socket and verify a new question arrives through the surviving tab. Closing both tabs ends
their subscription. A separately approved binding keeps its own connection, including when an
alias points at the same peer.

1. Attach macOS and iOS-sized viewers to the same remote terminal.
2. Interact with each terminal in turn and verify the configured sizing policy and lease
   expiry without oscillation. Move keyboard focus to surrounding app controls and confirm
   each visible interactive terminal remains fitted with no focus-to-resize badge.
3. Disconnect the focused viewer and verify the remaining viewer takes ownership.
4. HS2-3ZBQDG — with both devices attached and idle (only heartbeats), confirm the PTY
   size stays put and neither device shows the other's size (no ~5s oscillation, no
   "empty"/clipped terminal on the phone). Then interact on the phone (tap/type) and
   confirm the PTY follows the phone after the focus-hold; interact back on the desktop
   and confirm it follows the desktop. Interaction, not the heartbeat, transfers control.
   HS2-1YX5VS — repeat with a TUI that queries the terminal after a resize (Claude Code,
   `htop`, or `vim`) open in the desktop bottom drawer and the phone looking at the same
   terminal. Leave both idle for a minute and confirm the TUI never redraws at a different
   size. Reload the phone and toggle its Wi-Fi: a passive reconnect must not take the size
   from the device you last typed on.
5. HS2-SA08XA — on a real phone, open the Workspace grid and magnify a terminal. Confirm it
   fills the screen (no 5:3 letterbox), keeps 80×24 scaled to the available frame, and that a
   full-width TUI (e.g. `nano`, `htop`) renders without horizontal wrapping. Rotate the device
   and confirm the scale recomputes without changing the grid.
   HS2-WMN626 — on a real iPhone (Safari and the installed PWA), magnify a terminal and tap into
   it. Confirm the terminal shrinks to sit above the virtual keyboard (nothing hidden behind it),
   the top toolbar hides while the keyboard is up and returns when it is dismissed, the status
   bar/home-indicator safe areas are respected, and dragging or typing never pans the terminal
   sideways. Confirm magnification has no column-changing text-size button, then close with the
   toolbar's X. Automated coverage simulates the keyboard through a
   stubbed `VisualViewport`; only a device proves iOS's real keyboard and focus-scroll behavior.
6. HS2-3ZBQDG — on current **physical-device Mobile Safari**, use the server's ordinary
   LAN HTTP address (not localhost or an HTTPS tunnel), then repeat on HTTPS. Confirm visible
   scrollback glyphs in the Workspace grid, magnified terminal, and dedicated drawer. Type a
   unique line and confirm its visible glyphs after attach, focus, background/resume, device
   rotation, and reconnect. A renderer label or nonzero viewport size is insufficient: inspect
   painted text. LAN HTTP must work with `crypto.randomUUID` absent and `getRandomValues`
   present. If initialization is deliberately blocked, verify a readable terminal-local alert
   replaces the black surface. Automated actual-WebKit insecure-origin/PTY pixel coverage
   complements this physical device check; it does not emulate iOS background suspension.
7. HS2-S708S3 — in that dedicated drawer terminal, confirm the PTY stays 80 columns, chooses
   M rows to fill the available drawer height, width-fits without clipping, and recomputes M
   after rotation or drawer-height changes. Confirm read-only grid previews remain 80×24.
8. HS2-GMTQZM — on current **physical-device Mobile Safari**, focus the dedicated drawer
   terminal and confirm it occupies the complete visible screen with only the Exit control
   remaining. Open the software keyboard and verify the terminal's bottom edge and final row
   stay above the keyboard while its top edge follows any shifted visual viewport; rotate the
   device and repeat. Tap Exit and confirm the ordinary drawer chrome returns with focus on the
   selected terminal tab. Automated Chromium coverage exercises the same VisualViewport state
   transitions, but cannot reproduce iOS keyboard composition and safe-area behavior exactly.
9. HS2-KFBRSB — on a **physical phone** (iOS Safari and Android Chrome), fill a dedicated drawer
   terminal and a magnified terminal with scrollback (for example `seq 500`). Drag down and up
   with one finger and confirm the terminal scrolls smoothly, a flick glides and stops on the next
   touch, a tap still opens the keyboard without scrolling, and the page itself never rubber-bands.
   Run `less` or `nano` and confirm a drag moves through the file. Automated Chromium coverage
   drives synthetic DevTools touch drags; only a device proves the gesture feel.
10. HS2-CKS78M — on a **physical phone** (iOS Safari and Android Chrome), open a phone terminal with
    the soft keyboard up and confirm the key bar sits directly above it and tapping any key never
    dismisses the keyboard. In a shell: Ctrl then `c` interrupts `sleep 100`; Tab completes; ↑ recalls
    history; Alt then `b`/`f` moves by word. In `vim`: Esc leaves insert mode; arrows move; More → F1
    opens help. In `htop` or `mc`: F-keys and PgUp/PgDn work. Double-tap Alt to lock it, confirm the
    underline, and confirm leaving the terminal clears it. Automated coverage asserts the exact bytes
    and focus retention in Chromium; only a device proves keyboard retention and IME interplay.
11. HS2-FRB545 — on a **physical phone** (iOS Safari and Android Chrome), over both HTTPS and the
    plain-HTTP LAN host: in drawer focus mode and the magnified terminal, tap **Copy**, long-press to
    select part of the text with the native handles, tap **Copy**, and paste into another app to
    confirm only the selection was copied; repeat with nothing selected for the full text. Copy text
    in another app, tap **Paste** (accept the iOS Paste confirmation) and confirm it reaches the shell;
    deny it (or use the HTTP host, where the API is missing) and confirm the paste sheet opens, the
    native Paste callout works in its field, and **Paste** sends it with the keyboard returning to the
    terminal. With the keyboard up, confirm More shows the Clipboard group and using it keeps the
    keyboard up. Automated Chromium coverage grants or stubs clipboard permissions; only a device
    proves native selection handles, the iOS paste prompt, and the legacy copy fallback.
12. HS2-KKP8YJ — on a **physical phone** (iOS Safari and Android Chrome), hold one finger still on
    a drawer terminal (before and in focus mode) and on a magnified terminal. Confirm the
    word under the finger is highlighted after about half a second, with no iOS callout, loupe, or
    native text selection and no Android system menu, and that lifting opens the Copy / Copy Text… /
    Paste menu without raising the keyboard. Hold on a word and drag across lines before lifting;
    confirm the highlight follows the finger and **Copy** puts exactly that range on the clipboard
    (HS2-EYR96N). Hold the drag at the top edge and confirm the terminal scrolls back through
    earlier output while the highlight grows, at a controllable speed (HS2-4BARC8). Hold on blank
    space and confirm the menu offers only Copy Text… and Paste. Choose
    **Copy Text…** and confirm the Copy sheet opens. Long-press again, choose **Paste**, and confirm
    the clipboard reaches the shell. Confirm a slow drag still scrolls without opening the menu, and
    a quick tap still focuses the terminal. Automated Chromium coverage drives DevTools touch
    events, which cannot prove WebKit's callout suppression or the gesture's feel.
13. HS2-5DHHPV — on a **physical touch tablet** in landscape (an iPad without a trackpad, and an
    Android tablet), open a project terminal in the drawer and confirm Copy and Paste appear in the
    rail beside Hide drawer. Copy opens the sheet; Paste reaches the shell after the iOS paste
    prompt. Magnify a grid terminal and confirm its footer carries the same pair. Attach a trackpad
    or mouse to the iPad and confirm the pair disappears. Automated coverage emulates a coarse
    pointer in Chromium at 1180x820, which cannot prove Safari's pointer media reporting.
14. HS2-8JPRRC — on a **physical iPhone** (iOS Safari), tap into New ticket → Details, the
    inspector's details editor, the Add tag field, an attachment purpose select, and the ticket
    source repository search. Confirm the page never zooms in on focus. Automated coverage measures
    computed font sizes under Chromium phone emulation, which cannot prove Safari's zoom heuristic.
    For HS2-6NBH0W, open the real Details editor in the sidebar and reader at wide,
    medium, phone, and returned-wide sizes. Check flush text alignment, focus, and source text
    at both reader sizes. Resize the sidebar and reader with a fine pointer, reopen and reload
    to check their separate stored heights, and verify that a coarse pointer with content-sizing
    support grows to its text instead. In the MarkdownEditor demo, expand and restore the same
    draft while the frame keeps the Toolbar above its writing surface.
15. HS2-Q5TRYD — on a desktop with **classic (always-shown) scrollbars** (macOS "Show scroll
    bars: Always", or Windows), open an AI conversation with a permission request whose command is
    long enough that the card is taller than the dialog (shrink the window). Drag the foreground's
    scrollbar with the mouse and confirm it scrolls to Allow Once. Then use a short command that
    fits and confirm the transcript beneath the foreground stays clickable. Automated coverage runs
    with overlay scrollbars (no gutter), so it asserts pointer interactivity and hit-testing, not
    the drag itself.
16. HS2-RDF0YF — on a **physical phone** (iOS Safari and Android Chrome), open an AI chat in the
    terminal drawer. Confirm the rail shows the chat's tab with its name and no model or Save
    controls. Tap the composer: the chat opens full screen with the keyboard up and the composer
    above it, the model control, Save and **Exit** at the top. Type, then Exit: the drawer returns
    with the draft kept. Automated coverage drives Chromium phone emulation, which cannot prove
    the virtual keyboard's placement against the visual viewport.

### Local production host over Tailscale Serve

HS2-587N4D / HS2-747RTD — run `HOTSHEET_BROWSER_AUTH_MODE=remote npm run prod:rebuild` in `clients/web`,
then run `hotsheet-cli remote serve start` in another terminal. Run it again to confirm it
reports no change, and run `hotsheet-cli remote serve status` to confirm `added_by_hot_sheet`.
Open the printed HTTPS tailnet URL on a phone, request access, and approve its browser session
on the host Mac. Confirm
the app loads quickly, a project opens, a terminal attaches and streams, and live ticket
changes arrive. Open `http://127.0.0.1:4175/` on the Mac and confirm the local client
behavior; this browser also needs pairing while remote auth mode is enabled. Stop the host
with Ctrl-C and confirm the machine server keeps running. Run `hotsheet-cli remote serve stop`
and confirm `tailscale serve status` no longer lists the route while any other routes remain.
Restart the host without `HOTSHEET_BROWSER_AUTH_MODE` and confirm `remote serve start` refuses.

HS2-747RTD direct TLS: issue a certificate with `tailscale cert <node>.ts.net`, start
`HOTSHEET_BROWSER_AUTH_MODE=remote npm run prod -- --host 0.0.0.0 --tls-cert <node>.crt
--tls-key <node>.key`, and open `https://<node>.ts.net:4175/` on a phone. Pair the phone, then
confirm a terminal streams over WSS and that the session cookie is `Secure`. Automated coverage
uses a self-signed certificate on loopback; the fake Tailscale CLI never touches the tailnet.

HS2-EF4BGZ — run `npm run prod` in `clients/web`. On the printed loopback URL open
`/ux-demo`, then `/ux-demo/?component=attachment-gallery`, and verify the catalog and
selected component render. Check the theme, contrast and sidebar controls. Change
the component, resize to phone width and back, and reload to verify the selection. Open `/` and verify the
app starts normally. For the packaged app, launch it as usual and open `/ux-demo`
at its published local host URL. Automated coverage runs a production build on
loopback and the desktop's legacy argument forwarding has a unit test.

HS2-EFEWSC / HS2-6VQ5RV — after an explicit production rebuild and relaunch, keep the
host and server running while editing a Rust source file in the disposable checkout
where its binaries were built. Rebuild the web client and Rust executables in that
checkout without relaunching the host.
Refresh one client and open the project in a second browser. Both should remain connected
without a false build-mismatch or setup-template banner, and the second browser should still receive the
original client bundle. Restore the source file, then deliberately rebuild and relaunch;
confirm the new build is selected. Automated snapshot tests cover overwritten and
deleted working artifacts; the real LAN transition remains a manual check.

### Browser identities on ordinary LAN HTTP

HS2-76ZR5P — on physical Mobile Safari at the server's LAN HTTP address, create a ticket
with multiple attachments, cancel another draft then create again, draw two annotations,
regroup attachments, and open linked ticket readers. Add, rename, remove and recreate a
workspace visibility group. Create two AI chats, send turns, and reopen a saved conversation
twice. Confirm both new objects remain independent, each attachment gesture shares its batch,
and error/retry flows remain usable. Repeat after reload and over HTTPS. Automated WebKit
coverage checks the real insecure-origin capability boundary; device suspension remains a
manual check.

### Safari long-session memory (HS2-2G23X9)

In desktop Safari, identify the WebContent process for a Hot Sheet tab before sampling
it; the process name alone is insufficient when several tabs are open. Keep a
representative project open with active terminals and edit tickets over an hour or
until a tab reset occurs. Record the sequence, elapsed time, per-tab process RSS or
physical footprint at regular intervals, an idle interval, and any Safari memory
warning or reset. Repeat after a reload with the same project. The opt-in Playwright
WebKit profile in `docs/21-scale-stress-testing.md` exercises a disposable real
server and PTY, but cannot attribute an existing Safari tab or reproduce its
background and extension behavior.

### Host-approved browser pairing (HS2-7DBJMS)

Use a disposable synthetic store and a browser host explicitly configured with
`HOTSHEET_BROWSER_AUTH_MODE=remote`. At desktop, tablet and phone widths, request
access and confirm the screen shows the same request and durable server ids as
`hotsheet-cli remote sessions status` on the host Mac, without showing the
challenge. Approve read-only, continue, reload and reconnect; reads should work
while project/store writes and terminal input are refused. Check that local-only
file and desktop storage routes are absent. Approve a second read-write device,
exercise a write, revoke it from the host, and confirm an existing sync/terminal
socket closes within one second and subsequent requests fail. Repeat with
logout, rotation, expired challenge, five wrong redemptions, spoofed Origin,
missing CSRF, server restart, and a browser restart. Verify the local trusted
client and headless CLI continue without browser prompts. Do not use customer
data or capture a cookie/challenge in screenshots.

### Device grants and App Settings → Devices (HS2-85W6BE, HS2-DXM0YN)

With the same disposable remote-mode host behind Tailscale Serve, pair a browser
opened at `http://127.0.0.1:<port>` and one opened through the Serve URL. Approve
the first with `--admin --local` and the second plainly. The loopback browser
must show the native folder chooser from Open Project and open a project by path;
the Serve browser keeps the registered-project picker. Grant the Serve browser
admin from the first browser's Settings → Devices and confirm, without reloading
it, that its open Settings → Devices lists devices and can grant Host Access
(HS2-KTHQE5, HS2-A3TDNH); after granting it to itself, Open Project shows the
native folder chooser, again without a reload. Remove both grants and confirm the
page returns to the refusal and the registered-project picker. A plain session sees "Administrator
access required." Approve, reject and revoke from the Devices page and confirm
another open Devices page updates without reload. With both browsers on the ticket
list, start pairing from a third device: the admin browser's Settings choice and
Devices category show the count and a notice names the device, while the plain
browser shows neither (HS2-BZHMEV); rejecting it clears the count. Confirm a request still
redeems after 14 minutes and the proposed device name matches the browser and
platform on an iPhone, an iPad, and a Mac.

### Refused Devices changes (HS2-KT2ZKK)

In a disposable host, have the server refuse a pending pairing request rejection from
App Settings → Devices. Check the single failure toast and the reason in the panel.
Dismiss the toast, update the list, and confirm the request and its reason are still
visible. Resize wide, medium, narrow and back to wide. Allow the same action and check
that the request disappears and the reason clears after the list updates.

### Direct remote listener modes (HS2-W4JJJE)

Using only a disposable synthetic store, start the server off-loopback without a
transport flag and confirm it still requires an mTLS device certificate. Repeat
with explicit `--remote-transport http`, `https`, and `mtls`; the printed URL and
scheme must match each selection. For HTTP and HTTPS, pair a remote device from
a browser host configured with `HOTSHEET_BROWSER_AUTH_MODE=remote`, approve it
from a trusted loopback CLI, and verify REST, project/store, polling and WebSocket
access, read-only denial, and live revocation. Present the local bearer from a
second machine, including owner and stream routes and a forged
`X-Forwarded-For: 127.0.0.1`; every attempt must fail. Confirm HTTPS needs no
client certificate but verifies the server certificate, while mTLS still checks
the device certificate and ACL. Verify no HTTPS client silently switches to HTTP.
Treat an HTTP session cookie as visible to network observers and avoid using a
production account or customer content in this check.

### Desktop local and remote projects (HS2-BT4KN6)

With two disposable synthetic hosts advertising the same checkout id, open a
local project and then use desktop `+` → Remote project. Enter each explicit
HTTP or HTTPS address and port, confirm the shown protocol and durable server
identity, approve once from that host's trusted CLI, and open both remote
checkouts. Verify three independent tabs, server labels, ticket mutations and
change events on only the matching host. Restart one host and retry discovery;
replace its identity or revoke its session and verify that host fails closed
while the other two tabs remain usable. Review a changed binding with fresh
approval, then remove it and confirm its active stream closes and its selected
project no longer restores. Repeat after restarting the desktop to check the
machine-local selected pairs and private credential store. On a phone browser
connected to one host, confirm `+` still offers only that host's checkout list.
Inspect the rebuilt app at wide, medium and phone widths and after returning
to wide; verify the source choice, address form, project list and tab states
without clipping.

### Packaged Mac proxy to an mTLS peer (HS2-W6JHT1)

1. Use a packaged macOS app and a disposable Hot Sheet peer with separate homes
   and synthetic tickets on loopback. Start the peer in mTLS mode. Verify that
   a client that trusts its CA still fails without a client certificate.
2. Pair through the packaged local bridge with an issued client certificate.
   Confirm the peer refuses redemption before the trusted host owner approves a
   read-only session. Redeem after approval, open the remote checkout, and
   confirm that the packaged bridge returns its synthetic ticket.
3. Independently edit the ticket on the peer. Verify the bridge receives the
   matching update over a certificate-verified upstream WebSocket and can
   read the changed ticket.
4. Quit and relaunch the native app. Confirm it restores the approved project,
   opens a fresh upstream connection, and reads the exact new title after a
   second peer-side edit.

The one-Mac acceptance passed in the packaged native webview with a private
bundle using same-source synthetic credential fixture sidecars. Physical
two-machine verification (HS2-GV12FJ), signed clean-account verification
(HS2-R3AC9G), and the cross-transport matrix (HS2-WSGZZY) have separate checks.

### Systems screen with a real paired remote (HS2-DR0ZSQ)

With a disposable synthetic remote host paired in the desktop app and one of its
projects open in a tab, open Systems from the project strip's `server` button.
Confirm This Computer and the remote each show their own host name, cards,
capabilities and toolchains, that the remote's CPU card follows its own live
feed after selecting it, and that starting and stopping an AI session on each
machine changes its session count and AI Sessions Here without a reload. Close
the remote's last tab: its row keeps its live readings, now read through the
bridge's machine path (HS2-CMXKK2), with its CPU card still following its live
feed. Stop the remote host's server: within the backoff its row reads Not
reachable with why, and restarting it brings the readings back without a
reload. Revoke this computer on the remote host: its row reads Revoked. Repeat in the Tauri desktop host and on a
phone-width browser, where both rails open as overlays from the toolbar.

AI tool sign-in (HS2-S1FEYY): on a disposable machine with Claude and Codex
installed and AI-tool probes on, sign Codex out (`codex logout`) and leave Claude
signed in. Within ten minutes (the capability detection's lifetime) Systems shows
Claude Signed In and Codex Signed Out on that machine, and no account name or
email appears anywhere in the screen or in `orchestration capacity show`. Sign
Codex back in: it reads Signed In after the next detection.

Signed-out tool placement (HS2-ZRPZJJ): on the same disposable machine, with an
orchestration project whose only allowed tool there is Codex and placement on,
sign Codex out. After the next detection its ready card reads "Codex is signed
out" beside its machine, Why It Is Not Running says "Codex is signed out on
<machine>" with What to Do, its
Admission by Project line reads "Codex: Refused · signed out there", and no
session starts. Sign Codex back in: after the next detection the card starts a
session without any other action.

Re-checking sign-in while held (HS2-P2TCQS): repeat the placement check above,
but sign Codex back in while its step is held and touch nothing: the card starts
a session within about two minutes (the held re-check's step), not ten. Sign it
out again until another step is held, sign in, and open Systems (or the held
card's inspector): Codex reads Signed In and the step starts at once. With no
step held, a sign-in shows when Systems opens or at the next detection, and a
sign-out only at the next detection.

Signed-out role sessions (HS2-GK6HC8): with the same project's Coordination
Sessions on and Codex its only allowed tool, sign Codex out on the home machine
and make a step ready. The overview's Coordination Sessions reads "<Project>
Dispatcher: Not started: Codex is signed out on <machine>" and the decision log
"Did not start the dispatcher of <Project>: …", with no code shown. Sign in: the
dispatcher starts within about two minutes.

Admission by Project and Placement Limits (HS2-5H8R0N): with an orchestration
project open whose sites run on this computer and on the paired remote, select
each machine: its Admission by Project lists only the sites placed there, with
a Can start or Refused badge matching the orchestration inspector's Admission.
Run `hotsheet-cli orchestration admission set --max-sessions 0` on the remote:
its Placement Limits reads 0 within a few seconds without a reload, and its
admission turns Refused · session cap reached.

### Remote project terminals (HS2-PPHJMZ, HS2-JJKVJJ)

Use two disposable synthetic hosts; on one, register two checkouts, and give the
other a checkout with the same id. Approve the desktop's session read-write on
both. Open all three remote tabs plus a local project. In one remote tab create a
shell and an AI terminal from the drawer: each connects, `pwd` prints that
checkout's directory on its host, and typing echoes. Confirm the new terminals
appear only in that tab's drawer and grid, not in the second checkout on the same
host, the equal checkout id on the other host, or the local project; repeat from
each tab. Reload the desktop and confirm each terminal reattaches in its own tab.
Revoke the desktop's session on one host (or remove its binding) and confirm that
host's terminal panes disconnect within a few seconds while the other host's
terminals keep streaming. Re-approve the device read-only and confirm terminals
list but creating one reports the server's read-only refusal.

### Real-device mTLS enrollment

1. Enroll a second physical device against an off-loopback server.
2. Verify read-only and read-write ACLs independently.
3. Revoke and renew certificates and confirm enforcement without restarting the server.

### Native client UX

Exercise platform accessibility, background/resume, notification presentation, and
credential storage once the native clients exist.

For the desktop notification path (HS2-ZP869N), grant the packaged app notification permission,
open a project and leave it in the background, then publish a synthetic scoped notice through
the local server. Confirm one OS notification appears, the correct project bell increases, and
the notice stays in Pending without an interruptive popup after Pause Notifications is enabled.
Bring the app forward, mark it read, and confirm the 24-hour history retains it. Repeat with a
second project and a recipient that does not match the checkout user to confirm isolation.

### Mobile paged board touch swiping (HS2-ZYJMDP)

On a **physical phone** (iOS Safari, the installed PWA, and Android Chrome), open a project in
the Columns view. Swipe partway toward the next column and lift: the board should animate onto
the nearest column's leading edge (the next column when past halfway, otherwise back). Flick
quickly: momentum should settle on a column start, never between columns. Confirm that vertical
scrolling inside a column is not hijacked by the horizontal snap, that tapping a ticket still
pushes its reader, and that rotating the device re-snaps to a column. Playwright
covers wheel/trackpad snapping in Chromium and WebKit. WebKit snaps a short wheel tick onward
in its direction rather than back to the nearest start (HS2-Y8KKWR). Real touch momentum is manual.

### Phone navigation stack Back gestures (HS2-AZTESX)

On a **physical iPhone** (iOS Safari and the installed PWA) and an **Android phone** (Chrome),
open a project, tap a ticket, then tap a ticket link inside it (one in another project too).
Swipe from the left screen edge on iOS, and use the system Back gesture or button on Android:
each should pop exactly one pushed view, ending on the list with the tapped row still selected
and the list where it was scrolled. Type into a ticket's Details, swipe back, and reopen the
ticket: the text is saved. Repeat in a portrait iPad (768pt). Playwright covers browser Back,
Kerf's Back, and history entries in Chromium and WebKit; real edge-swipe and system-Back
gestures are manual.

### Feature areas on a second device (HS2-3GJZGG)

With a phone paired to this host, open App Settings › Features on the desktop and turn Drive with
AI on. Within a few seconds, and without a reload, the phone's project sidebar shows the Drive
button too. Turn it off again from a terminal with `hotsheet-cli settings set features.drive off`;
both clients drop the button. Playwright covers one client and the headless path against a real
server; two real devices on one host are manual.

### Experimental Workers view and Announcer across an upgrade (HS2-06BG7M)

On a machine whose previous build had the Workers view and the Announcer at their old default (on),
install the new build without touching App Settings › Features. Both are now off: no Workers choice
in the view switcher, no Announcer control, and both listed under **Experimental** with a maturity
line. On a second machine where `hotsheet-cli settings set features.workers-view on` and
`features.announcer on` were run before the upgrade, both stay on after it, and a Workers view left
open survives a reload. Playwright covers a fresh machine and the switch and headless paths; a real
upgrade over an existing `settings.json` is manual.

### Standby on a real phone or tablet (HS2-EQVZTZ)

On a **physical phone and tablet** (iOS Safari, the installed PWA, and Android Chrome), open a
project and tap the moon beside the sidebar toggle. The screen must stay on past the device's
auto-lock time (Screen Wake Lock), go dark-red on black, and show only that project. Switch to
another app and back: standby is still showing and the screen still stays on. Tap anywhere: the
app returns and the device sleeps normally again. Leave a desktop in standby overnight with
reduced motion off and confirm the layout has wandered a few pixels (burn-in drift) without
clipping. Playwright covers entry, exit, scope, alerts, freshness, and layout; real wake-lock
grants and long-run drift are manual.

### Mobile keyboard leaves the app at its origin (HS2-BCA512)

On a **physical iPhone** (Safari and the installed PWA), open an image attachment, choose
Annotate, draw a mark, type in the Annotation note, then dismiss the keyboard (tap the image or
Finish markup). The page must not zoom in when the note is focused, and once the keyboard closes
the app header must sit flush at the top with no empty band at the bottom. Repeat with another
text field (ticket title, search). Playwright pins the 16px coarse-pointer note size and the
root-scroll restore with a simulated offset; real iOS keyboard scrolling and focus zoom are manual.

### Web visual quality gate

For every change affecting rendered web-client visuals, inspect the real affected
`/ux-demo` components in a browser before completing the ticket:

1. Exercise every changed state and transition, including closed/open, hover, focus,
   selected, empty, populated, and disabled states that apply.
2. Inspect at a wide desktop viewport and at the narrowest supported component or
   workspace width; also inspect any breakpoint directly affected by the change.
3. Critique correctness and aesthetics: clipping, overflow, alignment, spacing,
   typography, contrast, icon visibility/centering, responsive flow, consistency with
   neighboring controls, and conformance with the wireframes and platform conventions.
4. Use screenshots for side-by-side comparison when useful. Record the inspected
   routes, states, and viewport sizes on the Hot Sheet ticket.
5. Keep automated interaction and geometry assertions as regression coverage, but do
   not treat them as proof of visual appeal or final conformance.

`clients/web` includes `domotion-svg` as a development dependency. Its bundled
Chromium is the local screenshot-review fallback when an interactive browser is not
attached; Playwright remains appropriate for automated interaction assertions.

### Settings view persists across projects

The browser regression for HS2-4J50K3 and HS2-G9FMQJ uses two projects with mocked
routes. It verifies that Commands stays selected when switching projects and that
each command draft stays with its own checkout. The `web-project-settings-state` row
lists the browser and unit checks. [Test coverage](TEST-COVERAGE.md)

For the live AI Tools check, open two projects in the app. Select AI Tools in one
project's Settings, switch to the other, and confirm the same view stays selected.

### Scheduled AI command handoff with a live provider (HS2-MB3BQE)

With a synthetic AI command and an installed provider, save a one-time schedule a minute
ahead with Auto-Start in a New AI Session. Leave the project view closed and confirm the
host creates one Up Next ticket, claims that exact ticket under the new AI session, and
opens a turn naming its qualified id. Repeat with Reuse or Start an AI Session and an
idle matching session, then with a mismatched provider; confirm reuse in the first case
and a new session in the second. A held ticket claim must leave delivery pending and
resume after the holder releases it. This live-provider check supplements the hermetic
real-store and fake-drive regressions without copying customer content.

For HS2-NAB1DA, use a disposable project and a provider configuration that rejects
handoff before sending. Confirm the ticket receives one stopped note and is still
available for manual work. The scripted real-store test covers the one- and five-minute
retry boundaries, the third failure, and the two-note limit without waiting on a live
provider. Keep the interrupted-turn check separate because delivery may already have
reached its provider.

### AI command click starts a live session (HS2-17Y2EC)

With a synthetic AI command and an installed provider, set the command's Action to
Auto-Start in a New AI Session and click it in the sidebar. Confirm one Up Next ticket
appears, claimed by the new session, and the session's chat opens a turn naming it. Set
Reuse or Start an AI Session with an idle matching chat open and confirm the click reuses
it. Hover the button and confirm the tooltip begins with the chosen action. The browser
suite covers the click against a real server without a provider; this check covers the
live hand-off.

### Command ticket auto-cleanup on live providers (HS2-27C161)

Use the safe synthetic GitHub test repository, then a GitLab and a Jira test project if
connected. Make one of them the checkout's default source, give a synthetic AI command
Auto-Cleanup Archive and Action Create Ticket Only, click it, and complete the ticket in
Hot Sheet. Confirm the response shows the ticket in Archive (on GitHub, the
`status:archived` label) with an Auto-Cleanup note. Switch to Delete and repeat; confirm
the ticket lands in Hot Sheet's Trash and Restore brings it back to Completed without
being cleaned up again. Close one more command ticket directly in the provider's own UI,
click the command again, and confirm that run moves it too. Only tickets completed after
Auto-Cleanup was turned on move: a command ticket completed while it was None stays put
after the next run, and switching Archive to Delete keeps the command's `cleanup_since`
while None and back restamps it. A provider that refuses
Archive keeps the ticket and logs a warning. The hermetic suites cover Markdown stores
and an injected provider; this check covers the provider-native markers.

### Command edit survives an immediate reload (HS2-25HAK3)

Playwright cannot route the `keepalive` request a real page unload sends, so the browser test
dispatches `pagehide` before reloading. In the running app, open Project Settings → Commands,
add or delete a command, and reload (or close the tab) within half a second. After reopening,
confirm the edit is still there.

### New ticket survives an eventually-consistent index (HS2-Y5PDHW)

The [retention unit tests](../clients/web/src/pending-created-tickets.test.ts) cover
stale pages, authoritative catch-up, deduplication and the 30-second retention limit.
HS2-8P2DM0 tracks the real-server test that forces the delayed index through a test-only
list delay; HS2-FRZCYE found that hook feasible.

In an isolated project, create several synthetic tickets while a second client edits
an unrelated ticket in the same project to trigger a change-stream refresh. Leave
the latest created ticket selected. If a fetched page omits it before the retention
limit, confirm the new rows stay visible and the latest stays selected. When a later
page includes it, confirm that the authoritative row replaces the temporary row
without a duplicate. Record a delayed-index result only when both pages are observed.

### OpenCode ACP live compatibility

Run `HOTSHEET_OPENCODE_LIVE=1 cargo test -p hotsheet-aitools
opencode_live_acp_turn -- --ignored --nocapture` with a configured OpenCode provider.
This verifies initialization, session creation, a streamed prompt, and completion against
the installed executable. Last verified successfully on 2026-08-25 with OpenCode 1.17.18.

### OpenCode ACP permission popup (HS2-K6HH96)

Fake ACP peers cover allow, deny, timeout, cancel, concurrent asks and session end, but
not OpenCode's own decision to ask. In a disposable project whose `opencode.json` sets
`"permission": {"bash": "ask"}`, start a driven OpenCode chat from Hot Sheet and send
"Run `git status` and report the branch". Confirm the permission popup names OpenCode
and `git status`. Allow it and confirm the command runs. Send the prompt again, Deny it,
and confirm OpenCode reports the refusal and the popup closes. Send it a third time and
press Stop while the popup shows. Confirm the popup is withdrawn and the turn ends as
stopped. Verified live on 2026-11-26 with opencode 2.4.1 (`{"permission":{"bash":"ask"}}`
resolves to `shell: ask`): Allow ran the command and a repeated command asked again; Deny
did not run it, and OpenCode ends the turn (`stopReason: cancelled`, shown as interrupted)
rather than replying; an ask left unanswered past the 600 s ACP turn timeout still
completed after Allow. That check found Stop ignored while the turn waited on an ask;
the ACP interrupt waker fixes it.

### OpenCode session push in a real TUI (HS2-PEJ962)

Open an OpenCode AI terminal from Hot Sheet (Connect, or `POST /terminals {"connect":"opencode"}`),
then send `POST /connections/<terminal-id>/message` with `{"text":"…","banner":"…"}` and with
`{"command":"agent_cycle"}`. Confirm in the attached TUI that the banner toast appears, the prompt
appears in the session and a turn starts, and the agent indicator switches (Build → Plan).
Automated tests replay the protocol but cannot see the rendered TUI. Last verified on
2026-10-17 with opencode 1.17.18 (spike PTY capture plus a live Hot Sheet launch).

### OpenCode Drive command dispatch (HS2-AE37AJ)

OpenCode 1.17.18 exposes the Hot Sheet skill as `hotsheet` in `GET /command` for this checkout.
In a disposable project with a harmless `hotsheet` skill, `POST /tui/execute-command` with
`{"command":"hotsheet"}` returned `200 true`, but the attached TUI did not start a session and
`GET /session?roots=true` remained empty. Do not treat that response as confirmation of skill
execution. Drive sends its normal prompt through `prompt_async` until a direct command path
has an observable completion signal and a live TUI check.

### Codex first message (HS2-8R7SN0)

Open a new Codex AI terminal in Hot Sheet and, before typing into it, send a prompt through
`POST /connections/<terminal-id>/message`. Confirm it appears as one submitted prompt,
including when it contains multiple lines. Try another message before the SessionStart hook
reports, and confirm it is refused rather than submitted twice. After the hook reports,
send a second message and confirm Codex receives it through `codex-queue`. Repeat with a
reattached terminal and a shell terminal to check that neither gains a fresh bootstrap.

### Codex interactive permission-hook compatibility

Run `HOTSHEET_CODEX_LIVE=1 cargo test -p hotsheet-cli
launch_codex_interactive_permission_contract -- --ignored --nocapture` with authenticated
Codex CLI credentials. The test installs a vetted temporary project hook, causes a real
Codex turn to request Bash approval, verifies the documented `PermissionRequest` payload,
returns a native deny, and confirms the command did not run. Production launches retain
Codex's `/hooks` hash-review gate; only this isolated drift test bypasses persisted trust.

### AI shell permission prompt in app

In the app, open a project's shell terminal, run `claude` (and separately `codex`), and ask for
a command that needs approval. The permission prompt must appear in the Hot Sheet app, not in
the shell, and the app's answer must be honored (HS2-HE4AVD). Real interactive tools can't run
in CI; the automated tests prove the route-back environment reaches the shell.

### Codex hook trust and the terminal connection state (HS2-EV1XK3)

In the app, open a project's AI shell with Codex after `hotsheet-cli setup --refresh`.

1. Before reviewing the changed hooks with `/hooks`, the drawer tab shows the warning `unplug`
   icon after about 15 seconds, and a command needing approval prompts in the terminal.
2. Run `/hooks` and trust Hot Sheet's hooks, then restart Codex. The tab shows `plug`, and the
   next approval appears in the app.
3. Exit Codex. The `plug` icon goes away.

Repeat with `codex` run by hand in a plain shell terminal (only the `plug` state applies there).
Real interactive Codex trust cannot run in CI; the automated tests drive the same hook adapter
and server routes.

### Driven chat permission modes with real tools (HS2-NHRDMW)

The mode plumbing is automated against fake drives and a scripted Codex daemon. The live
probes below cover selected Claude operations; the remaining in-app checks use an AI chat
from the terminal drawer:

Live headless validation (HS2-YAS0FR, 2026-10-22): Claude Code 2.1.307 in `stream-json`
mode ran an `auto` Read without a Hot Sheet hook bridge request. An `auto` Bash `pwd` with
an explicit native `permissions.ask` rule emitted one `PermissionRequest` and completed
after an allow response from an isolated local bridge. A `manual` Write likewise emitted
one request and completed on allow. An `auto` POST to a disposable local server ran without
an ask; Claude classified it as allowed.

Live in-app validation (HS2-KMNQ21, 2026-11-04): `clients/web/scripts/live-claude-permission.mjs`
drives the rebuilt production client in Chromium against an isolated host and home with the
signed-in Claude Code 2.1.318 (`node scripts/live-claude-permission.mjs` from `clients/web`;
evidence in `target/live-claude-permission/`).

- **Auto:** asked for nothing. An in-project `rm -rf`, a force push, `curl ... | sh`, and an
  explicit unsandboxed network retry all ran or failed without a prompt. Claude's own sandbox
  and classifier decided each one. HS2-53RV01 keeps Auto as the default and describes it as
  allowing commands and other actions without a prompt, including changes to files or Git history.
- **Accept edits:** a Write outside the workspace reached the Hot Sheet popup. **Allow Once**
  wrote the file; **Deny** left it unwritten, and Claude reported the bridge's denial.
- **Mode shield:** the chat tab's shield named the mode throughout.

Re-run the script after a Claude upgrade.

1. Claude under `Accept edits`: ask for a file edit (no popup) and a shell command (popup).
2. Switch the chat to `Auto` from the model menu's Permissions submenu: a harmless read-only
   command runs without a popup. Claude 2.1.318 also ran every risky action tried without
   asking (HS2-KMNQ21), so do not expect an Auto popup; Claude's classifier decides.
   On Claude Code 2.1.307, also exercise a temporary explicit native ask rule for a harmless
   command: confirm the corresponding `PermissionRequest` reaches Hot Sheet exactly once,
   its allow and deny answers are honored, and disconnecting the bridge denies the ask.
3. `Plan only` makes no edits; `Bypass permissions` asks for confirmation first and then runs
   without popups.
4. Codex under `Ask when needed`: an action outside the workspace sandbox reaches the popup;
   under `Never ask` it fails instead of asking.

Each chat tab's shield names the active mode throughout.

### AI completion confidence rubric compliance (HS2-DWTJ43)

The storage, write surfaces, and display are automated; whether a live agent follows the
prompt-level rubric is not. After refreshing a project with `hotsheet-cli setup --refresh`,
have Claude and Codex each complete a small ticket and confirm the completing note has a
`## Confidence` section with the integer and one high/medium/low line per factor (request
clarity, context, verification realism, scope deviation/assumptions, deferred gaps), that
the same integer arrived as structured `confidence` metadata (`hotsheet-cli show` prints
`confidence: NN`), and that the web inspector shows the matching header badge.

### AI chat transcript selection with a screen reader (HS2-S9W63Q)

Playwright asserts the accessibility tree. What a real screen reader announces is not
automated. With VoiceOver on macOS (Safari and the Tauri app), and NVDA on Windows if
available, open an AI chat in the terminal drawer and in the conversation dialog, then check:

- The transcript's message area is announced as the multi-selectable "Conversation Messages"
  grid.
- Each message is a row that reports selected or not selected when it gets focus.
- Cmd/Ctrl+Space and Shift+Enter announce the selection change.
- Up/Down and Home/End move between messages.
- Activity groups and skipped-message dividers read as ordinary rows without a selection state.
- Their Activity toggle remains operable.

### Prepare terminal text (HS2-HT9ESB)

1. Select a live drawer terminal on desktop, then open **Prepare Terminal Text…**.
   On a physical phone, open it from the focus toolbar with the keyboard hidden
   and from **More Terminal Keys** with the keyboard up.
   In a compact drawer rail, expand search and verify Clear and Hide stay
   visible. Close search to show **Prepare Terminal Text…** again.
2. Type several lines. Press Escape or the close button and confirm the modified
   editor stays open. Choose **Save Draft** and confirm the terminal receives
   no input. Reopen and reload the same tab to confirm the draft is restored.
3. Switch to another terminal and check that its editor has its own draft.
   Return to the original terminal, select **Discard**, and confirm it reopens
   empty. Enter a new multiline selection and choose **Send Text**.
4. Confirm the original terminal receives one paste and regains focus.
   Repeat with a foreground program that uses bracketed paste. Check that the
   editor stays readable and its actions stay reachable as the keyboard appears.

### Mobile gallery pinch (HS2-BM78ME)

- On a physical iPhone in Safari, open an image in the media gallery and pinch outward over the media. Confirm that only the media enlarges while the top and bottom controls remain visible and usable.
- Pan enlarged media with one finger, pinch inward, then repeat after closing and reopening the gallery. Confirm that normal Safari pinch behavior remains available outside the media stage.

### Phone Workspace Grid fit (HS2-7VV2KN)

- With two live terminals on a physical phone, including one first opened in the drawer, open the Workspace Grid. Confirm that one full-width 80×24 preview appears per row, that both terminals remain reachable by vertical scrolling, and that tapping a card still opens the magnified terminal. The drawer terminal must keep an 80×24 PTY claim while shown in the phone grid.
- Zoom out to two cards across, reload, and confirm the phone preference persists. Zoom back in; switch to a desktop viewport and confirm its grid fit is independent.

### Grid tiles claim scaled 80×24 (HS2-JQCGQF)

- Run Claude Code (or another full-screen TUI) in a drawer terminal, then show the drawer project grid and the Workspace Grid on a desktop window. Confirm the tile shows a full 80-column, 24-row screen scaled to the card and that the TUI does not truncate its own lines.
- Step every zoom level with − and + in both grids and confirm the tile stays 80 columns by 24 rows at each one; only the card size changes (HS2-JWKD3W). Close the terminal in other windows or devices first: a viewer that drives the PTY more recently makes the tile mirror its size by design (HS2-1YX5VS).
- Return to the drawer tab and confirm the TUI reflows to the drawer's full width and height.

### Rulesync local policy migration review

Follow `guidance/rulesync/README.md` with a disposable copy of a real project that has
handwritten guidance and nested `hotsheet:specifics`. Select Rulesync ownership before
generation, retain backups, and review the automatically saved
`.rulesync/rules/project-local.md`. Confirm it includes unmarked prose and nested
specifics, and excludes managed reusable sections. Review customized managed text
separately before generation.
Review dry-run output against the backups, including customized managed-block text.
Confirm one Up Next consolidation ticket appears after the switch, repeated switches
and applies reuse it while open, and a later change after completion creates a new
task. Update `AGENTS.md` or `rulesync.lock` directly, run the standalone Rulesync
status check, and confirm it queues the same review flow. Confirm the task never
copies project prose into its body. Commit the review's regenerated `AGENTS.md`,
complete the review, run the status check, and confirm no new task appears
(HS2-2QG2DR); then commit a `rulesync.lock` change and confirm a new task appears.
Clone the project to a second path linked to the same ticket source, read its
guidance, and confirm it reuses the first checkout's review instead of queueing
another (HS2-AGT3WT).
Repeat with no linked ticket source: Project guidance should show a pending-review
notice at wide and phone widths with the Ticket sources action and headless retry
command. Link a writable default source and confirm the ticket appears immediately
and the notice clears. Make the source temporarily unwritable and confirm linking
still succeeds while the notice remains until a successful retry.
After generation, verify the chosen reusable sections appear once, local policies
remain readable, CLAUDE imports AGENTS, and Hot Sheet refresh leaves both files unchanged.
Make a further local-rule edit and generate again. Rebuild local-only guidance and
return to builtin ownership; verify that edit survives and integrations still work.

Automated coverage checks representative fresh/existing fixtures and all writer
transitions. This manual review covers the human judgment needed to classify arbitrary
project customizations during an actual migration.

### Remembered permission owner (HS2-7T5GPN)

With two code projects sharing one Git ticket store, remember an approval from one
project and open Settings → Permissions in each. The answer must identify only its
owning code project's name and path. Link a second provider, change the default
ticket source, and reopen the preview, full dialog, and match editor; the owner
must remain the code project. An old source-scoped answer, if present before
discard, must say it is a legacy ticket-source answer with its original source
identity. In each project's live remembered-answer confirmation, verify that the
owner path, AI-session reach, and lifetime name separate facts. Repeat at desktop
and phone widths.

### Native credential smoke (HS2-SFVWN5)

Unattended isolation, artifact mismatch refusal, and cross-process synthetic
credential flows are automated; see the fixture contract in
[the testing guide](12-code-organization-and-testing.md#1276-fixtures--ci).

After desktop staging, optional `npm run desktop:test:native` verifies the staged
release backends with their real native credential port. Run this only in an
attended or disposable native credential environment, using synthetic data. It may
require OS credential authorization. The default `desktop:test` instead verifies
the staged bridge/runtime with synthetic debug backends and prints that mode; it
does not claim packaged native backend validation.

### Findings correction return (HS2-AEBJYN)

Use a disposable pool with the verified schema-three runtime; never open a live pool
until all members switch. Hand off a regular Findings note, return it with an exact
Review return note from Handoff, and repeat from Verifying after explicitly releasing
the integrator claim. Assign a NEW correction operation, preserve the original note,
and verify/complete corrected findings without an empty commit or CI. Replay the
original return after the correction claim and after completion: it must preserve
that claim and leave the original Blocked, refusing Done. Keep an unrelated code CI
record pending throughout. Confirm an older schema-two runtime refuses the disposable
upgraded pool instead of mutating returned originals.

### Browser draft attachment recovery on LAN (HS2-2HF3H4)

On a disposable rebuilt server, open the real app from an insecure LAN origin in WebKit
and Chromium. Stage synthetic binary and empty files in Create ticket; check recovery
finishes, reload and reopen, and verify names and content survive. Remove a file, cancel,
then stage another and create the ticket; verify exact attachment bytes and metadata.
Inspect wide, medium and narrow, including wide-to-narrow-to-wide, while staged and after
creation. Existing Blob/File recovery records remain readable without clearing IndexedDB;
unreadable records remain visible/removable and block submission until recovered or removed.

### Browser draft collection across tabs (HS2-9J99CX)

On a disposable rebuilt server and a fresh browser profile (secure `localhost` origin), stage a
synthetic file in Create ticket in tab A, open the same project in tab B and clear B's draft so
the saved session no longer names the file. Reload tab B repeatedly and reopen tab A's composer:
the file stays attached and restorable. Close tab A; the record may only disappear from the
origin's IndexedDB after two later page loads at least 24 hours apart. On an insecure LAN
origin, confirm nothing is collected and staging still works.

### Desktop draft collection (HS2-RR4PMF)

In a packaged build with a disposable app-data directory (`HOTSHEET_DESKTOP_STORAGE_DIRECTORY`), stage two
synthetic files in Create ticket, remove one reference by clearing it in a second launch while the first
stays open, and confirm both records remain while the first app runs. Quit both, then run
`--collect-desktop-draft-files` with the bundled Node against that directory twice more than 24 hours apart
(or relaunch): only the unreferenced record disappears, and the staged file still restores. Force-quit the
app during a large save and confirm the next collection reports an aborted run and deletes nothing.

For HS2-ZK9RAG, with the same disposable directory, run a pre-ownership build (before HS2-K17CD0) and a
current build at the same time. Stage a synthetic file in the older build, clear the project's draft from
the current build so no saved session names it, and run the collection repeatedly more than 24 hours apart:
the older build's `draft-files-v1` record stays and still submits, while a current build's unreferenced
`draft-files-v2` record is collected.

### In-app prompt replacements (HS2-WMZ6Z5)

In the packaged Tauri application, rename an attachment from its item menu in the inspector and modal reader. Verify Enter/blur finish, Escape cancellation, blank/no-change behavior, failure retention and a later edit. Create and cancel a command group in project settings, including a duplicate name. Option/Alt-click an AI drawer choice; verify initial values, unknown-provider validation, blank model and Provider Default effort, effort-select reset and unsupported-model disable, and that Cancel/Escape starts nothing. Run an explicitly chosen real provider only in an authorized native smoke session. Check keyboard focus and wide/medium/phone/wide transitions. No browser-native prompt should open.

### GitHub first installation (HS2-FDTJ98)

With a synthetic/new GitHub sign-in that has no installations, open Connect GitHub Issues.
Check the Install Hot Sheet on GitHub link at wide, medium and phone widths, then return
wide. Open it and verify the selected host's registered App page. After granting a
repository on GitHub, use Refresh list and confirm the repository is offered and the
link changes to Add another account or organization. Repeat for a configured Enterprise
origin; without its slug map, confirm operator instructions and no guessed public App URL.

### Repository suggestions after an asynchronous list (HS2-2055AY)

In a rebuilt real app with synthetic repositories, open Connect GitHub Issues and type
a path while the repository list is loading. Leave the suggestion list open, deliver
the list, and confirm the list stays open with the typed-path create option. Edit the
path to match a newly loaded repository and confirm the matching option is offered;
restore the typed path and submit it. Inspect the open list at wide, medium, phone,
then wide again without clipped options or lost focus.

### Remote registry foundation (HS2-1Y45MZ)

Use only disposable homes and synthetic issued device credentials. Read `remote identity` on the peer, then `remote register` with its explicit server id and a private credential bundle file. Confirm `remote list` works while the peer is stopped, reports stale cached observations and never exposes secrets or paths. `remote checkouts` must withhold usable checkouts on outage, identity change, invalid certificates and local revocation. Restart with the same home and renew a server leaf under the same CA: discovery must recover without review. Replace the machine home or CA: discovery must fail until `remote review` explicitly supplies the old revision/identity and new pairing material. Repeat registration and revocation, try a stale review revision, and confirm the authenticated service and `hotsheet_remotes` tool observe the same machine registry. Test remote device revocation separately from local registry revocation.

The synthetic automated CLI/service/MCP and TLS lifecycle cases passed on 2026-10-30. The operator enrollment checklist above was not performed with real devices or credentials. There is no rendered UI in this foundation.

### Headless pairing bundle and local listener on a real second machine (HS2-FZXXTG, HS2-QPJQ7A)

On the serving machine, run `cert init --host <name>`, serve with `--bind 0.0.0.0:8787`, and confirm `serve --list` reports it `healthy` with a `remote listener:` line and that a CLI write prints no "may be local only" note. Write a bundle with `cert issue <device> --bundle <file> --origin https://<name>:8787 --role read-write`, copy it privately to the other machine, run `remote register --label <label> --bundle <file>` there (expect one keychain prompt), then delete the file on both machines. Start a Claude session on the serving machine from the orchestrator and confirm a permission prompt reaches Hot Sheet rather than Claude's own terminal. Automated coverage uses two isolated homes on one machine (`crates/hotsheet-server/tests/mtls_site.rs`); the real network, the real keychain and a real Claude hook remain manual.

### Desktop pairing bundle import (HS2-P8N4H0)

From a desktop host with a disposable Hot Sheet home, open Remote Project and
choose Import Pairing Bundle. Cancel the native chooser once, then select a
synthetic bundle issued by a second host. Confirm that only the suggested server
address and server ID appear. Edit the suggested address, connect, and open a
project from the discovered list. Repeat with an address for a different host
and confirm that the connection is refused. Check that a bundle without a
suggested address leaves the address available for entry.

### Pairing through Tailscale Serve (HS2-H4REBS)

Use two machines on one tailnet with disposable homes and synthetic projects. On the
peer, run the browser host in remote mode (`HOTSHEET_BROWSER_AUTH_MODE=remote`) behind
`tailscale serve`. On the other machine, open Remote Project → Add Server and enter
`https://<peer>.<tailnet>.ts.net` without a port or CA. Approve the request on the peer
with `hotsheet-cli remote sessions approve <id>`, press **I Approved It — Connect**, and
confirm that the peer's projects are listed. Then confirm each refusal:

- The peer's `/remote-identity` answers 401 without a session.
- A request carrying `X-Hotsheet-Secret` or `?secret=` is not authenticated by it.
- A peer with a private CA fails until its CA path is supplied.

Not yet performed with real machines. The live loopback case in
`remote-auth-server-integration.test.ts` covers the same flow on one host.

### Hook and MCP terminal attribution (HS2-HBA9Z8)

Use an isolated rebuilt server and two synthetic AI terminals sharing one directory.
After the startup grace, inspect the drawer and dashboard `missing` tooltip. Raise an
authenticated synthetic permission for the intended terminal and keep it pending:
its trusted report must already appear in `/terminals` and the change stream, while the
combined badge says `mcp_missing`. Register a live synthetic MCP lease first without a
terminal id, then for the other terminal, then for the intended terminal. Only the last
step makes the intended badge `connected`; project connectivity alone does not. Ignore
the popup presentation while retaining the pending request to inspect the badge, then
deny the synthetic request. Remove/re-add MCP presence and clear/re-report the hook;
check both directions without reloading. Repeat an ask with absent/stale terminal
attribution: the inbox may show it while neither terminal acquires a hook connection.
Inspect wide/medium/phone/returned-wide states and match the original tab component
capture. For a real incident, record the exact tooltip, terminal snapshot and read-only
hook diagnosis at the same time; synthetic state reproduction alone does not identify
that incident's cause. Never use the running user host or real customer actions.

### Primary AI session icon (HS2-YHQM67)

Open two Claude terminals on a synthetic project. Confirm both tabs show a connected plug and
only the older one shows the plug plus a heart with the "Primary session" label. Close it and confirm the
other tab takes the heart without a reload; reopen a terminal and confirm the role stays.

### Choosing the feedback-primary session (HS2-H3S7YQ)

With two Claude terminals and a shell on a synthetic project, right-click the newer AI tab and
choose Receive Feedback Notifications. Confirm the heart moves to it in this window and in a second
browser window without a reload, and that a human note on a synthetic Started, unclaimed ticket is
delivered to it. Confirm the shell tab and the current derived primary show the command disabled
with a reason. Choose Stop Receiving Feedback Notifications and confirm the oldest session takes the
heart back; choose again, close the chosen terminal, and confirm the oldest session is primary.
Repeat once with `hotsheet-cli terminal feedback-primary <id>` and `--clear`. Restart the server
and confirm the choice is gone.

### Codex questions in the app (HS2-D0QTGB)

In a Hot Sheet Codex terminal on a synthetic project, ask Codex to pose a question with its
question tool. Confirm the "AI waiting for your answer" notice shows its title and options,
send an answer from the notice, and confirm Codex receives it as user input and the notice
clears. Repeat answering in the terminal instead, and with two Codex terminals asking at once.
On Codex 0.177.0 or later, submit an in-app answer to a native question while another
question remains visible in the terminal. Confirm delivery clears the matching native
question and retains the other question and its draft. Include two prompts in one
request and confirm each answer reaches the corresponding prompt (HS2-VETYKA). Ask for two
prompts with the same title, answer them differently from the notice, and confirm Codex receives
each answer for its own prompt (HS2-56T9X6).

For HS2-54AT5H, hold a synthetic reply while a prompt with the same tool item and a later server
timestamp appears. Complete the old reply once successfully and once with a refusal. Confirm each
replacement keeps its draft, visibility, and controls. Reconnect while the current question is open,
then minimize, reload, and restore it from Minimized. Confirm Answer in Terminal opens the selected
terminal when the server clears the prompt before returning the reply. Inspect the popup through the
wide, medium, narrow, and wide-again transition in both color schemes.

For HS2-M6VHW4, hold a send and confirm pending disables duplicate input. Complete it
without a recognized queue receipt: keep the unconfirmed status and Open Session,
with no Send Answer or Answer in Terminal. Minimize, reload and restore; the same
uncertainty must remain. A known pre-send refusal preserves the draft and permits
retry; a dropped response must not. Confirm input from a different session does not
clear the question, then consume it in the asking session. Inspect both color schemes
through wide/medium/narrow/wide transitions using synthetic content only.

### Human ticket feedback to AI sessions (HS2-25TP3N)

Use a synthetic Started Git ticket claimed by a live AI session.
Add a human note and answer a FEEDBACK NEEDED prompt. Confirm that each committed
note sends only a short ticket reference to the claimed session and records a
delivery activity note. Repeat while the driven chat is busy, with the claimed
session unreachable, with two reachable same-project sessions, and with no
session. With two reachable terminals and no claim, confirm the note goes to the
older (primary) terminal; close it and confirm the next note goes to the other
(HS2-DB2FQ2). Confirm the chooser stays within the project/source, the start action
opens a session, and a completed-ticket Not Working report remains separate.
With the ticket store temporarily read-only, choose a session for a saved note:
the session receives one reference, a retry is refused, and after restoring
writes and restarting the server a retry still sends nothing while the ticket
gains the delivery activity note (HS2-WKRFD5).
HS2-XG3RP6: open two live AI terminals in one synthetic project.

1. Let the newer one claim and release the ticket, then add a human note. Confirm that the newer terminal receives it, not the older primary.
2. Confirm that the inspector shows **Sent to** followed by that tab's title and "It last worked on this ticket."
3. Close that terminal and add another note. Confirm that the primary receives it and that the notice says the last session is not connected.
4. From a shell in the checkout with the app running, run `HOTSHEET_ACTOR_ROLE=human hotsheet-cli edit <slug> --note …`. Confirm that the CLI prints the receiving session and why.

### Announcer audio on a real device (HS2-5PSQJQ)

The Announcer is an experimental area (HS2-06BG7M): turn it on in App Settings › Features first.

On a rebuilt local macOS server with a synthetic project, open Announcer and play
one retained item with Browser voice, then Mac voice on server. Check that both
are audible on the client device, stop and restart playback, select another
item, switch voices while audio is pending, and close the panel. Confirm that
only the selected synthetic item plays and no temporary speech file remains.
Repeat with an incoming synthetic live event while Live is enabled. The browser
suite uses fake audio to verify request and state wiring; it cannot hear output.

### Announcer editing of a real agent session (HS2-RKYCTP)

The Announcer is an experimental area (HS2-06BG7M): turn it on in App Settings › Features first.

With Live on, drive a real Codex and a real Claude session on a synthetic project
through a task that reads and searches the code, edits a few files, runs tests,
and commits. Listen for a few minutes: routine reading, searching and editing
should appear on screen as an occasional summary ("codex looked through the code
for …") but not be said (HS2-G3HJZH), and neither should turn starts and ends;
nothing said should be "ran zsh" or a path or flag. Test runs, commits and
permission requests should be said promptly in the first person ("I ran the unit
tests, and they passed"); ticket claims are narrated as Highlights (below). The first utterance and any switch to
another project should start "For <project>," (HS2-MR8GA4), and a Codex test run
should say whether it passed. Judge whether the pace feels edited rather than
exhaustive. Unit and browser tests pin the policy; only listening can judge the
pace.

### Announcer Highlights with the real AI tool (HS2-G3HJZH)

The Announcer is an experimental area (HS2-06BG7M): turn it on in App Settings › Features first.

Automated tests never run a real model. On a machine signed in to `claude`, with
the Announcer open and Live on and both **Highlights** switches on, have an agent
claim a synthetic ticket, post a `## Preliminary thoughts` note with a
`note_summary`, file a follow-up with `--follow-up-to`, ask a `feedback_needed`
question, and complete it. Within about 5 to 25 seconds of each write, listen for a
conversational first-person line that names the ticket's short slug ("For <project>,
I started investigating …"); a bare claim or a test phase may be shown but not
said. Turn **AI wording** off and repeat a note: the template line ("An update on
… (SLUG): …") is said. Use a synthetic summary longer than 200 characters with a
distinct final sentence. Confirm the complete line can be read in the scrollable Announcer card,
at desktop and phone widths, and the template voice says the final sentence (HS2-BMAW2B).
Turn **AI importance** off: the rule decides what is said.
Sign out of `claude` (or rename it on PATH) and confirm templates and rules still
work. Judge whether the AI's choices of what to say match "important / interesting
milestones, tests / task completions / failures, permissions / questions".

### Grid sidebar touch swipe on a phone or tablet (HS2-EZSQDF)

Open Workspace Grid with two synthetic projects on a phone (iOS Safari and Android
Chrome) and open the operations sidebar. Swipe left and right across a page:
it snaps to Gauges, then Triage, and back, and the page dots follow. Scroll a
long page vertically and confirm the dots stay fixed at the bottom. Reload and
confirm the last page returns. Kerf browser-tests a real swipe in Chromium only
(`KF-0QJ2K3`); the Hot Sheet suite covers dots, arrow keys, and trackpad scroll.
On a Mac, also swipe two fingers horizontally on the trackpad in Safari: each short
swipe settles on the adjacent page. Playwright's WebKit wheel is a phaseless
wheel tick, not a trackpad gesture, so only this manual check covers Safari's
gesture path (HS2-RHJB8B).

### Grid sidebar Host Stats page on a real host (HS2-0WVTWP)

Open Workspace Grid on a supported macOS host with two synthetic projects, one local and one on a
remote host, and open the operations sidebar. Page to the fourth dot, Host Stats: it shows the same
host header, callouts, Resources, AI Allowances, Storage, and Network as the Project sidebar's Host
Stats page for the selected project, and the remote project's tab names the remote host. Generate
disk and network activity and confirm the readings move. Turn Live activity off in Settings: the
fourth dot disappears and Completion shows; turn it on again and Host Stats returns. Reload on Host
Stats and confirm it comes back.

### Claude Code session allowances on Host Stats (HS2-6Q98HJ)

Configure the `hotsheet-cli claude-status-line` wrapper (see
[Claude Code session usage](host-health.md#claude-code-session-usage)) and open a Hot Sheet
terminal running Claude Code. Before its first response, Host Stats' AI Allowances shows
"Claude Code · latest session" reading "Not reported", and no "Not supported" footer names
Claude Code. Send one short prompt: without reloading, the card shows 5h and Weekly bars with
"Resets …" matching Claude Code's own `/usage`. Close the terminal: the card returns to "Not
reported". With two Claude terminals, the card follows whichever reported last. Do not copy the
account's figures into tickets or captures. This stays manual because a real status line needs
a signed-in Claude Code session and a model turn.

### Named native profiles on Host Stats (HS2-62M866)

On a machine with distinct authorized native profiles, register two aliases of the same provider
using `native-auth-profile register`. Open the Host Stats page in a synthetic project and check that
each alias has its own card and that an unavailable profile shows Unavailable. For Codex, observe
one existing App Server per profile and compare the windows against its native usage read. For
Claude, configure the optional status-line wrapper in the profile's effective settings, then use
`terminal open --tool claude --native-auth-profile <alias>` for each alias and send a short prompt
where approved. Verify the named reading appears independently of the ordinary latest-session
card. Close or reattach one terminal, unbind one alias, and re-register a replacement directory.
The other profile continues independently, and the revoked or rebound profile does not retain the
old data. Check the same labels and controls at wide, medium, narrow and restored wide widths in
both schemes. Record only pass/fail, counts and synthetic aliases.
Live named-profile acceptance is tracked in HS2-BJDRJV.

### Largest growing directory on a real host (HS2-KK02QB)

Run a packaged or release server with the host health sampler on and a registered checkout that
has a linked worktree. Open Stats. Within a few seconds the Disk card reads "No growth measured
yet", because the first walk only records sizes. Write about 1 GB into the worktree's `target`
directory with a synthetic file. Close Stats, wait 15 minutes, and open Stats again. The opening
walks at once, and the card reads "Grew most: worktrees/<name> +1 GB in 15m" or longer. Reopen
Stats within 15 minutes and confirm that the line does not change, because a fresh walk is not
repeated. With a large number of worktrees, confirm that the line ends in "· partial walk" rather
than naming a directory the walk did not reach. Check the server log and a host channel replay (`/rt/host/poll`):
neither contains the worktree name, only the `disk_growth` status. This check stays manual
because automated tests cannot wait for the hourly cadence on a real volume.

### Remote project Stats on a real paired remote (HS2-0TRWE1)

On a desktop paired with a real remote server on a different machine, open a local project and a
remote project. Open the local project's Stats: the host section names this machine with "Server
host". Select the remote tab while Stats shows: the section names the remote's host with "Paired
Remote", and its disk, memory and CPU match the remote machine, not this one. The CPU card's
per-core meter moves at the remote's own load. Stop the remote server: the section keeps the last
snapshot under "Host health may be out of date." and never switches to this machine's numbers;
start it again and the warning clears without a reload. Attach a new disk to the remote and
confirm the banner names it and says the choice is made in Hot Sheet on that machine, with no
Monitor or Ignore. Select the local tab: this machine returns. This stays manual because the
automated test plays both machines with one server.

With two real paired remotes, open two projects on one and one on the other, then open
Cross-Project Stats (HS2-2396Q3). It shows this machine first, then one section per remote server
in host-name order, each matching its own machine. Stop one remote: its section stays and shows
the stale warning. Close that server's last tab: its section disappears. Close one of the other
server's two tabs: its section stays.

### Selected host gauges and CI layout

Open the Project Live sidebar and Workspace Grid Gauges with synthetic projects. On a supported
macOS host, generate disk, network, and GPU activity. Check that compact Live shows readable totals
and expanded views keep those totals with the device details. Transfer data through a VPN and verify
the physical-link total stays separate from the tunnel row. Where a physical external disk is
available, reconnect it and verify its rate appears after two readings. Confirm the selected host's
name and readings when switching between projects on different servers (HS2-Y85WKB, HS2-YQBEC0,
HS2-TZBFQN). Check that an expanded CPU graph with core readings keeps the aggregate value visible
(HS2-H6CKF2).
On a Linux host (HS2-257Y7D), generate disk and network activity and check that Host Stats
shows the whole disks (no partitions, loop or device-mapper rows) and the network cards in the
total, with Docker bridges, `veth` links and a VPN tunnel shown but not counted. Where a USB disk
is available, attach and detach it and confirm the total never duplicates it (HS2-W5EZZ8 covers
the same check on macOS).

At 390×420, open the Project sidebar for a synthetic host before it has reported a resource
sample. The compact card remains visible and the footer's top divider appears while more content
is below it. Scroll to the bottom to move the divider to the header. Let the host report, select
Host Stats, then make the readings stale. The selected page stays usable. Reopen the project while
the host has yet to report again and confirm that Project scrolls directly and the saved Host Stats
page returns after the next report (HS2-4F4EBG).

Use the sidebar CI fixture to move from `9:59` to `10:00` and from `59:59` to `1:00:00`. Compare the
branch row position and verify the CI context action at each face (HS2-JR5ADM).

### Jira advisory process claims (HS2-BPKM76)

For HS2-2MZWZT, open the same Jira ticket in the web inspector and reader at
wide, medium, and narrow widths, then resize wide to narrow to wide. Inspect
two live worker claims, a provisional offline claim, a queued operation, a
needs-attention operation, and a malformed remote property. Confirm conflict
and uncertainty copy remains legible, automatic handoff stays paused, and
Claim/Renew/Release appear only for valid current-session state. Reconnect and
refresh to confirm the projection updates without periodic requests. Exercise
the checkout-qualified MCP status/event tools against the same linked source.

For HS2-315TEM, disconnect the synthetic Jira site while the Hot Sheet server
stays up. Confirm the notice reads Provider unreachable, offers only Claim
Provisionally and Refresh, and turns pending with automatic handoff paused
after the claim. Reload, reconnect Jira, refresh, and confirm the same claim
becomes active. A malformed marker or a stopped Hot Sheet server must offer no
claim action.

For HS2-WHW46N, leave the same synthetic Jira ticket open in two independent
browser sessions. Claim, release, and reconcile a provisional operation in one
session, and confirm the other notice updates through the change stream without
Refresh or periodic requests. Exercise conflict and reconnect while the second
notice is open; check wide, medium, narrow, then wide again.

On a synthetic Jira issue with Browse and Edit issue permissions, assign the
current credential user, then create an advisory claim through the checkout
qualified route or `provider-advisory-claim`. Confirm the property appears under
the issue's entity properties and no issue comment or notification is created.
With two independent workers, confirm concurrent live markers show conflict and
block automatic handoff. Release one exact owning operation and confirm the
remaining claim reconciles. Disconnect, admit a provisional claim, restart the
server, reconnect, and confirm replay uses the original operation id and clears
the provisional flag. Test missing Edit permission and an expired pending claim;
both must fail closed. No customer content belongs in claim markers or captures.
For v2 cleanup readiness (HS2-0QEPRW), use a timestamped operation ID, verify
Jira's `Date` header is present and within 60 seconds of the local clock, and
confirm a stale same-ID event beyond 24 hours cannot become live. A legacy v1
Release property remains present and is never treated as reclaimable.
For HS2-HTYZAG, seed a synthetic Jira issue with v2 Claim/Renew/Release
properties older than 24 hours plus two skew windows, a current other-worker
Renew, and v1 markers. Submit a new advisory write: only the old v2 keys should
be deleted, then the write should reconcile. Interrupt a DELETE and its
readback in separate runs; neither may publish the new write, and a retry must
recover. At 1,000 total issue keys with no eligible v2 key, verify the write
is refused before PUT. At more than 1,000 keys, reads stop for operator
recovery. Retain every v1 marker even when expired or released.

### Orchestration target capacity and admission (HS2-J8PRTV)

Use disposable machine homes and synthetic projects only. No rendered interface is
added by this ticket. The automated CLI/HTTP/MCP flows pass with scripted readings and
one real-host reading; this checklist needs real machines and has not been run.

1. On a machine running several AI sessions, run `orchestration capacity show
--checkout <id>` and compare free RAM, CPU and each session's `resident_mb` with
   the system's own activity monitor.
2. Set `orchestration admission set --max-sessions 1` on a paired remote machine and
   confirm `orchestration admission check --target` from the orchestrating machine
   answers `reduced` or `refused` with `session_cap_reached`.
3. Run the same checks against a Linux server (HS2-24PQ1R).

### Orchestration validation steps (HS2-WN0MXZ)

Use disposable machine homes and synthetic projects only. No rendered interface is
added by this ticket. The automated CLI/HTTP/MCP flows run real processes on macOS
and in Linux CI; this checklist needs real machines and has not been run.

1. On a paired remote machine, add a profile to the target project's
   `.hotsheet2/validation-profiles.json` that runs its real test command for several
   minutes. Run `orchestration validation run` from the orchestrating machine and
   confirm it waits to the end and records the exit code and digests.
2. Restart the remote server while such a step runs and confirm the result becomes
   `unverified` with `execution_lost` and the step is not started again (HS2-7BTV98).
3. Run a step whose command starts background processes past its timeout and confirm
   none survive on the remote machine.
4. Repeat steps 1 and 3 against a Windows server (HS2-2R32SD).

### Orchestration target tickets (HS2-AZ15GA)

Use disposable homes, synthetic projects and the always-safe internal testing
repositories only. The automated flows cover git sources on a local and a real
remote server; external providers are covered only by refusal paths. Not yet run:

1. Bind a target whose source is a GitHub, GitLab or Jira connection on an internal
   testing project. Create a ticket with `orchestration ticket create`, repeat the
   command, and confirm exactly one issue exists and carries the operation marker.
2. Update its title and status, link it from a second orchestration ticket, and
   confirm `orchestration ticket links --resolve` shows both links resolved.
3. Disable the connection on the target machine and confirm the next operation is
   refused without contacting the provider.

### Orchestration permission requests and audit (HS2-XHQ1EH)

Use disposable machine homes and synthetic projects only. The automated CLI, HTTP,
MCP and browser flows pass; this checklist covers what needs two real paired
machines or a desktop notification and has not been run.

1. Bind a target to a paired remote checkout and confirm reads work without any
   permission. Have an AI session create a target ticket: confirm the permission
   card appears in the desktop app (and as a system notification when the window is
   hidden), names the orchestrator and the target project, and offers no Allow This
   AI Session. Answer Allow Once and confirm the same call then succeeds once.
2. Answer Always Allow on a second request and confirm Settings → Permissions lists
   the rule with the target project and the orchestrator; revoke it there and
   confirm the next action asks again.
3. Revoke the pairing on the remote machine and confirm the next action is denied
   with `target_unavailable`.
4. From a second machine, request the permission, access and audit routes of the
   first with a read-write device certificate and confirm each is refused.
5. In a session launched by Hot Sheet, run `orchestration permission answer` and
   confirm `forbidden`; run `permission list` and `audit` and confirm they work.
6. Start the planner in a disposable orchestration project with a target write that
   asks a person (HS2-REMFB3). Let its turn finish while the request waits. Answer
   Allow Once through the card and confirm the same planner receives the decision
   notice, reads the current permission list and retries only the original
   operation, without a new goal question or manual continuation. Repeat with a
   Deny and confirm it reads the decision without retrying the denied operation.
   Answer a request during an active turn and confirm the outstanding decision
   reaches the planner at its safe point. Close the requesting planner before
   answering another request and confirm a replacement does not receive its notice.

### Orchestration target declarations and bindings (HS2-4J6V46)

Use disposable machine homes, synthetic projects and credentials only. No rendered
interface is added by this ticket. The synthetic automated CLI/HTTP/MCP flows pass;
this operator checklist has not been run with real paired devices.

1. From a provider-only registered project, use explicit `-C <configured-host-source>`
   and `--project <checkout-id>`. Read an absent declaration without creating a file;
   add a retained target ULID, rename/reorder, remove and repeat with current/stale
   revisions. Confirm tombstones cannot be dropped, reused or resurrected, and a
   rename-back rotates revision. Correct a descriptive repository hint through PUT.
2. Inspect a local checkout and a paired remote checkout. Confirm path-free candidate
   identity/capabilities, `usable:false`, no binding/reservation/manifest writes and
   no credential export. Bind explicitly with the inspected destination and expected
   revisions; perform a fresh resolve. Retarget/revoke after inspect: bind must fail
   until a new deliberate inspection/review succeeds.
3. Stop/restart a synthetic peer, renew its same-CA leaf and review a same-identity
   address move. A fresh retry recovers without target rebind. Change server/CA,
   checkout or source authority: preserve the old binding as stale/unusable and
   require old/new identity review. Test partial missing provider config, disabled
   sources, unsupported metadata and an older peer with no advertisement.
4. Exercise CLI, authenticated HTTP, and actual MCP `--path`, `--server`, `--project`
   parents through list/add/rename/remove/bind/unbind/resolve plus inspect. Check
   wrong bearer, read-only/denied roles and off-box writer denial of all binding,
   resolve and inspect operations before credential/network access.
5. Corrupt/remove the owning project registration, provider config, manifest and
   identity. Exact binding read/unbind must remain available without source/runtime
   construction or project recreation. For an existing project wrapper, stale cached
   routes fail plainly; they must not start a server or reopen the owner for cleanup.
6. Check bounded input/output, redirect refusal, mismatched post-response identity,
   atomic old/new persistence, quota exhaustion with existing-key disable, and
   interleaved delayed success/failure/review/unbind/revoke. Equal/backward clocks
   never revive an obsolete proof. No target ticket/AI/grant operation is dispatched.

### Project-local permission automation after browser reset (HS2-QAGSJK)

Use an isolated test project and browser profile. Set Project Settings → Permissions to
Auto-Allow after 5 seconds, confirm the gitignored `.hotsheet2/settings.local.json`
contains `permissions.automation`, then clear that browser profile's site data. Reopen
the project and confirm Settings still shows Auto-Allow after 5 seconds and a synthetic
permission request follows it. Open a second project with no setting and confirm it
stays Off. Change the first project from another window and confirm the original
window updates. Repeat with a denied local-file write: the UI must restore the last
saved choice and show an error, without approving a request from an unsaved choice.

### Windows in-process terminals (HS2-2TD7M7)

On a native Windows x86_64 build, start a server with a disposable store and no
`--no-terminal-broker` flag. Confirm startup reports in-process terminal hosting,
open a synthetic `cmd.exe` terminal, send input, and observe its output and close.
Restart that server and confirm the old terminal is gone, matching the documented
Windows persistence limit. Run the managed credential-cache/account tests on the
same build; a Unix broker compile error must not prevent them from starting.

### Windows turn job object: Stop, nested launch, Ctrl-C (HS2-34QZZH)

On a native Windows build, use a disposable store with an isolated `HOTSHEET_HOME`, run
`hotsheet-cli setup claude`, and watch the turn's process tree (Task Manager's Details view).

1. In a Claude chat, run a long `ping` with its Bash tool, then press Stop. The `claude`,
   `bash` and `ping` processes all end.
2. Have a turn run `hotsheet-cli trigger claude`, whose own turn runs a long `ping`, then press
   Stop on the outer chat. Both turns start, and every process of both ends.
3. Run `hotsheet-cli trigger claude` in a console window with a long `ping` running, then press
   Ctrl-C. The whole turn ends.
4. Have a tool start a background process and let the turn finish. The turn ends at once and the
   process keeps running.

**Result, 2027-01-02, Windows 11 ARM64, commit `328cec5ca`: all four pass with a stand-in
`claude`.** The real server and CLI ran it; it spoke the stream-json protocol and started real
`bash`, `ping` and nested `hotsheet-cli` processes. Stops used the chat interrupt route, not the
Stop button. Ctrl-C was typed into a console window: the tree ran untouched for 5 seconds, then
ended within 1 second of the key. Step 4 used `hotsheet-cli trigger`. Not covered: the real
Claude Code binary (not installed on that machine) and x86_64.

Step 4 passes only if `claude` does not pass its own output pipe on to the background process.
When it does, the turn stays busy until that process ends (HS2-T0ZGR0).

### Terminal launch relay with real launchd (HS2-HYF56Y)

Automated tests use a fake `launchctl` and a relay started by the test, never the real
launchd. On a Mac logged in to its desktop, verify the launchd-specific parts by hand.

1. Use a throwaway machine home and a temporary agents directory so the agent label is
   unique and the real agent is untouched:
   `HOTSHEET_HOME=<tmp>/home HOTSHEET_LAUNCH_AGENTS_DIR=<tmp>/agents HOTSHEET_LAUNCHCTL=/bin/launchctl`.
2. Run `hotsheet-cli terminal-relay install --server <built hotsheet-server> --json`.
   Confirm the label is `com.smalltale.hotsheet2.terminal-relay.<hash>`,
   `launchctl print gui/$(id -u)/<label>` shows it running, and the reported relay
   bootstrap is `live`.
3. Run the install again. It reports `already_current` and the relay pid is unchanged.
4. Start a disposable server under a null bootstrap port. One way is a short script that
   calls `task_set_special_port(mach_task_self(), TASK_BOOTSTRAP_PORT, 0)` and then execs
   the server. Its log shows the broker was launched by the launch relay, and the
   broker's `health` is `live`. Open a terminal and run `ls`.
5. Kill the server with SIGKILL and confirm the broker is still running. Run
   `terminal-relay uninstall`, which boots the agent out. Confirm the relay is gone, the
   broker and its terminal are still running, and `launchctl print` no longer finds the
   label.
6. Run `hotsheet-server -C <store> --stop --kill-all-terminals` and confirm it reports one
   killed terminal. Remove the temporary directory.

For the packaged app, launch the desktop app from Finder. Confirm `hotsheet-cli
terminal-relay status` reports the default label as healthy and naming the bundled
`hotsheet-server`. Then quit the app and confirm that its terminals keep running.

### Resource-claim token route from a guest VM (HS2-FMHH9Y)

Automated tests reach the token route over loopback and through a router with a
synthetic non-loopback peer address, never from a real guest over TLS. With a VM whose
host-only network can reach the host, verify the exposure choice in
[36-resource-claims.md](36-resource-claims.md) §36.11 by hand. Use a throwaway
`HOTSHEET_HOME` and store.

1. On the host, run `hotsheet-cli cert init`, then start the server with
   `--bind <host-only address>:<port> --remote-transport https`.
2. On the host, run `hotsheet-cli resource acquire vms/guest-check --duration 10m` and
   pass the printed `renewal_token` into the guest as `HOTSHEET_RESOURCE_CLAIM_TOKEN`.
3. In the guest, with the server certificate trusted, send
   `POST /resource-claim-token/renew` with `Authorization: Bearer <token>` and
   `{"duration_ms": 600000}`. Confirm 200 and a later `expires_at`; on the host,
   `hotsheet-cli resource show vms/guest-check` shows the same expiry.
4. In the guest, confirm that `GET /resource-claims/vms` and `GET /tickets` with the same
   bearer token, and with the server secret, both answer 401.
5. In the guest, send `POST /resource-claim-token/release`. Confirm 200, then that a
   second release answers 403 `token_invalid` and the host shows the resource free.
6. Restart the server with the default loopback bind and confirm the guest can no longer
   connect.

### Orchestrator-started session in its target checkout (HS2-WEFJV8)

Automated tests launch the workspace fake agent, which reports the files and
environment it sees but never reads them. With a real tool, use a throwaway
`HOTSHEET_HOME`, a server store, and a second git project with its own linked store
that has never been opened in a client.

1. Declare and bind the project as a target of itself, grant `sessions_manage` for
   the tool, and store a policy that lists it (§26.7, §26.8).
2. Run `hotsheet-cli orchestration session start --project <owner> --target <id>
--operation-id manual-1 --tool claude` (repeat with `codex`).
3. Confirm the answer has `tool_setup.wrote` above zero, and that the project now
   holds the tool's instruction file and MCP configuration naming its own store.
4. In the session's drawer tab, ask the tool to list its Hot Sheet MCP tools and to
   show the Up Next queue. Confirm it answers from the project's own store.
5. Stop the session with `--force` as a person. Remove the temporary directories.

### A planner waiting on its tool's first-run question (HS2-5RYXNN)

Automated tests stand in for the tool's `SessionStart` hook report. Real first-run
questions appear only for a real tool in a project it has not opened before. Use a
throwaway `HOTSHEET_HOME` and an orchestration project with one bound target and one
open goal ticket, never opened by Claude or Codex.

1. Press Propose Plan with Claude (repeat later with Codex).
2. Confirm `hotsheet-cli orchestration plan show --project <owner>` reports
   `session.tool_ready: false` and the Orchestration header reads
   `Planner waiting in its terminal` while the planner's drawer tab shows the trust
   question.
3. Answer the questions in the drawer tab. Confirm the header changes to `Planning`
   without reloading, and `plan show` reports `session.tool_ready: true`.
4. Stop the planner and remove the temporary directories. The tools record trust for
   the directory in their own user configuration.

### mTLS certificate renewal (HS2-MSXYJN)

On two real machines with a certificate binding (see Remote registry foundation): on the serving machine run `cert renew <device>`, then open the binding's remote tab on the other machine. Confirm the tab loads without any prompt, `remote list` shows the binding's revision advanced, and `cert list` on the host no longer shows Waiting for Device. Let a test device certificate expire (or issue one with a shortened clock in a scratch home), approve it, and confirm the row reads Export Needed; run `cert export <device> --bundle <file>`, import the bundle on the device, and confirm it connects. In App Settings → Devices, choose Renew Certificate on the Host Certificate row while a remote tab is open and confirm the tab keeps working. Automated coverage runs both sides on one machine (`crates/hotsheet-server/tests/mtls_site.rs`, `mtls_renewal.rs`); the real network, the real keychain and the browser's OS certificate store remain manual.

### Download Renewal from App Settings → Devices (HS2-6GZ1XX)

With an Export Needed row (an expired test certificate renewed as above), in the desktop app and in a local browser: open App Settings → Devices, choose Download Renewal… from the row's selection menu (right-click, and once from the workspace toolbar's "…", HS2-6348BN), keep Pairing Bundle (.json) and choose Download (HS2-KQ8NEP), and confirm one `<device>-renewal.json` lands in Downloads (the desktop app saves there without a dialog), a toast names it, and the row turns to Waiting for Device with "Renewal downloaded". Confirm the menu no longer offers Download Renewal and `cert export <device> --bundle -` now refuses with "already exported". Import the file on the device (`remote review ... --credentials-file`, or the desktop's Import Pairing Bundle), confirm it connects and the row leaves Waiting for Device, then delete the file. Choose Renew Certificate on another Export Needed row after downloading it and confirm a fresh download works and the first file no longer connects. From a paired administrator browser without Host Access, confirm the entry is disabled and the row says to download it on the host. Automated coverage: `crates/hotsheet-server/tests/remote_auth.rs` (authorization, one-time, headers) and `clients/web/tests/certificate-renewal-download.spec.ts` (real server, Chromium and WebKit); the desktop webview's save to Downloads and the device import remain manual.

### QR initial device enrollment (HS2-KQ8NEP)

On an isolated test host with a reachable signed LAN name or IP, establish trust in its CA on a real phone
using a separate trusted channel. Compare the CA SHA-256 fingerprint before trusting it. Then:

1. In App Settings → Devices, choose the workspace toolbar's Add Device… pill (HS2-6348BN), enter a synthetic name, role and reachable address. Create Link. Confirm the QR and visible fingerprint, one-time link and host-only passphrase.
2. Scan on the phone, confirm the verified HTTPS origin, download the `.p12`, and enter the passphrase from the host screen in the phone's certificate importer. Confirm the main server accepts the new client certificate with its exact chosen role. Repeat with the other role.
3. Confirm the host dialog removes the QR when the link is redeemed, retains the passphrase until Done, and the device certificate row appears. A second use of the QR fails. Cancel another unused enrollment and confirm no row appears. Repeat through `cert enroll <name> --role read-only --ttl 10m --host <name-or-IP>` and `cert cancel-enrollment <id>`. Let a short CLI enrollment expire and confirm no certificate is issued.
4. Confirm a fresh device without the CA installed cannot silently bypass certificate validation. Verify actual iPhone profile install and trust prompts, and the normal renewal/revocation flow below. Record the physical outcome in HS2-TBEP3N without screenshots of live enrollment secrets.

### Import a device .p12 package (HS2-KQ8NEP)

Automation proves the package's contents, passphrase checks and the one-time export (`crates/hotsheet-tls/src/pkcs12/tests.rs`, also read back by OpenSSL when installed; `crates/hotsheet-cli/tests/cert_p12.rs`; `crates/hotsheet-server/tests/remote_auth.rs`; `clients/web/tests/certificate-renewal-download.spec.ts`). Only a real device proves that its importer accepts the file and presents the identity. On a host with `cert init --host <LAN address>` and an mTLS listener (`serve --bind 0.0.0.0:8787`), for each target:

1. Run `hotsheet-cli cert issue <device> --p12 <device>.p12` and note the generated passphrase (the `passphrase` field, printed once). Repeat once with `--password-file` holding a chosen passphrase of at least 12 characters, and confirm a shorter one is refused before any certificate is issued.
2. **iPhone or iPad:** AirDrop or mail the file to the device, open it, install the profile in Settings → General → VPN & Device Management with the passphrase, and confirm the profile lists the certificate named `<device>`. Open `https://<LAN address>:8787/` in Safari: it asks to choose the certificate and the page loads; without the profile the handshake fails. Trust the project CA (Settings → General → About → Certificate Trust Settings) if Safari warns about the server.
3. **macOS Keychain Access:** open the file, enter the passphrase, and confirm the login keychain shows `<device>` as an identity (the certificate with its private key) and the project CA. Open the listener in Safari and Chrome and choose the identity when asked.
4. **Firefox:** Settings → Privacy & Security → Certificates → View Certificates → Your Certificates → Import, enter the passphrase, confirm `<device>` appears, and open the listener.
5. **Chrome on Windows or Linux (when available):** import into the system store (Windows) or Chrome's certificate manager (Linux) and open the listener.
6. Renewal: expire a test certificate as in the renewal steps above, choose Renew Certificate, then Download Renewal… → Certificate Package (.p12) → Download in App Settings → Devices. Confirm the dialog shows the passphrase once with Copy Passphrase, Done drops it, and the row turns to Waiting for Device. Import the renewal on the device with that passphrase and confirm its first connection retires the old certificate. Confirm `cert export <device> --bundle -` and a second Download now refuse with "already exported".
7. Delete every test file and remove the test identities and profiles from each device.

### A browser collects its renewed certificate (HS2-9RNVS5)

Automation proves the route's identity rule, the one-time record and its interplay with PEM fetch and host export, the package contents, and retirement over a live mTLS socket (`crates/hotsheet-tls/src/renewal/tests.rs`, `crates/hotsheet-server/tests/mtls_renewal.rs`), and the banner and passphrase dialog through the real app with the page's device requests sent over a real client certificate (`clients/web/tests/browser-certificate-renewal.spec.ts`). Only a real browser proves that it presents its OS-installed certificate, imports the renewal and switches to it after a restart. No Hot Sheet listener serves the web client over mTLS yet, so these steps drive the device routes from the browser's developer console on the mTLS origin. On a host with `cert init --host <LAN address>` and an mTLS listener (`serve --bind 0.0.0.0:8787`), for Safari, Chrome and Firefox in turn:

1. Issue a test certificate with `cert issue <device> --p12 <device>.p12`, import it as in "Import a device .p12 package" above (Keychain Access for Safari and Chrome, Firefox's certificate manager for Firefox), and open `https://<LAN address>:8787/cert-renewal`. Choose the certificate when asked and confirm the JSON names `<device>` with `"ready": false`.
2. From the console on that origin run `await (await fetch('/cert-renewal', {method: 'POST'})).json()` and confirm `"state": "renewal_requested"`. On the host, confirm App Settings → Devices shows the row as Renewal Requested with a badge, then choose Renew Certificate.
3. Run `await (await fetch('/cert-renewal/fetch-p12', {method: 'POST'})).json()`, save `p12_base64` as `<device>-renewal.p12` (for example `atob` into a Blob and an object URL), and note the passphrase. Confirm in the Network panel that the answer carries `Cache-Control: no-store`. Run the same call again and confirm 409 `already_collected`.
4. Import the renewal with that passphrase into the same store, remove the old identity, and restart the browser. Open `https://<LAN address>:8787/cert-renewal` again, choose the new identity, and confirm `"state": "ok"` and an expiry about 90 days out. On the host, confirm the row is OK with the new fingerprint, and that the old identity (re-imported from step 1) now fails the handshake.
5. Confirm the host log and `renewals.json` hold no passphrase or key material. Delete every test file and remove the test identities.

### Show in Drawer for a remote orchestrated project (HS2-6E32N4)

Automated tests cover the peer's answers over real TLS and the client's routing with
those shapes; they do not drive the desktop bridge against a second machine. Use two
machines paired as remote servers, a real AI tool on the peer, and an Orchestration
project on the first machine.

1. In the desktop app, open two projects of the peer in remote tabs, then add one of
   them to the Orchestration project (+ Add Project).
2. Start a session on it (`hotsheet-cli orchestration session start --project <owner>
--target <id> --operation-id manual-drawer --tool claude`). Wait for the tool to
   connect.
3. In Settings → Orchestration, open the project's detail. Confirm **Show in Drawer**
   is enabled and opens the session's terminal in that remote tab's drawer, not in the
   other remote tab or the Orchestration project's tab, and that the terminal echoes
   typed input.
4. Close the remote tab. Confirm Show in Drawer is disabled with its reason; reopen the
   tab and confirm it is enabled again.
5. Stop the session as a person.

### Role prompt and joining with a real tool (HS2-2DPGDY)

Automated tests deliver the role prompt to the fake agent's OpenCode-style API and
register the worker in the pool themselves. With real tools, use a throwaway
`HOTSHEET_HOME` and a target project that has a coordination pool (run
`hotsheet-cli coordination --project <target> setup` once).

1. Start a session for each of `claude`, `codex` and `opencode` as in the
   HS2-WEFJV8 steps above. Note each answer's `role_prompt`: `pending` or
   `delivered`.
2. Wait for each tool to finish starting. Run `hotsheet-cli orchestration session
sync <session-id> --project <owner>` and confirm `role_prompt` is `delivered`, and
   that the tool shows the prompt naming `hotsheet-worker` and its worker id.
3. Confirm each tool runs the worker skill and that
   `hotsheet-cli coordination --project <target> status` lists its worker id. Sync
   again and confirm `joined_at_ms` is set.
4. Stop each session as a person with `--force`. Remove the temporary directories.

### Antigravity launch prompt (HS2-KK3CCE)

Antigravity (`agy`) declares `[launch] prompt_args = ["-i", "{prompt}"]`, so an
orchestrated session gets its role prompt on the command line and reports
`role_prompt: at_launch`. Automated: the plugin test pins the declaration, and
`remote_servers` `hs2_kk3cce_*` starts a stand-in under that declaration and checks its
argv and `at_launch`. Verified on a real, signed-in agy 1.5.10 (2026-11-18, synthetic
prompts only): `agy --help` lists `-i` / `--prompt-interactive` and no positional
prompt; `agy -i "Reply with the single word READY"` answered `READY` and stayed
interactive; a two-line prompt arrived as one prompt; in an untrusted folder agy shows
its trust dialog first and runs the prompt after it is accepted. Repeat after an agy
upgrade:

1. Run `agy --version` and `agy --help`; record the version and confirm `-i` /
   `--prompt-interactive` is still listed.
2. In a trusted scratch project, run `agy -i "Reply with the single word READY"`.
   Confirm agy answers READY and stays open for another prompt (it must not exit like
   `--print`).
3. Repeat step 2 with a two-line prompt and confirm both lines reach agy as one prompt.
4. Start an orchestrated session for `antigravity` as in the HS2-WEFJV8 steps and
   confirm its answer's `role_prompt` is `at_launch` and agy shows the role prompt. In
   a folder agy has not trusted yet, accept the trust dialog first.

### Codex bootstrap role prompt (HS2-N1GZFE, HS2-4R5MNJ)

A newly spawned Codex TUI gets the orchestrator's role prompt by a one-shot bracketed
paste into its terminal (`codex-pty-bootstrap`). A paste typed while Codex still shows a
first-run dialog (update notice, folder trust, hooks review) can be lost. The HS2-4RVDJC
rerun lost one, while an earlier trial kept one through the same dialogs. So the paste
is now held until the TUI shows its composer (HS2-4R5MNJ). While held, `role_prompt`
reads `pending`, not `delivered`. If the composer never appears within the role prompt
window, the prompt reads `failed` and nothing is typed into a dialog. Repeat this check
after a Codex upgrade that changes its start-up screens or its composer placeholder
("Ask Codex to do anything"):

1. In a scratch folder Codex has never opened, start an orchestrated Codex session
   (Propose Plan or the HS2-WEFJV8 steps). While the update notice, the trust dialog or
   the hooks review is shown, confirm the session's `role_prompt` is `pending` and the
   prompt text is not typed into the dialog.
2. Answer the dialogs as a person would. When the composer appears, confirm the role
   prompt is pasted once, a turn starts, and `role_prompt` becomes `delivered`.
3. Repeat in a folder Codex already trusts with no update pending. The prompt is pasted
   as soon as the composer is drawn.
4. Leave a dialog open past the role prompt window (10 minutes). Confirm `role_prompt`
   becomes `failed` and nothing is typed when the dialog is finally answered.
5. If Codex changes its composer placeholder or dialog titles, the markers in
   `crates/hotsheet-server/src/routes/session_messages.rs` (`COMPOSER_MARKERS`,
   `NOT_READY_MARKERS`) must change with it. Record the outcome on HS2-4R5MNJ.

### Propose Plan with real AI tools (HS2-4RVDJC)

Automated tests run the planner as a fake agent that only reports its launch and
prompt (HS2-HCW7MD). This check runs the `hotsheet-planner` skill with real, signed-in
`claude` and `codex`. A real run spends the tool's quota: two proposals per tool are
enough. Use a throwaway `HOTSHEET_HOME`, a server started with `--no-terminal-broker`,
and synthetic projects only.

1. Create three git projects with their own standalone stores (`hotsheet-cli init
--standalone --at <store> --prefix <P>`): the orchestration project and targets Alpha
   and Beta. Register all three (`POST /checkouts`), declare and bind Alpha and Beta as
   targets of the orchestration project, and remember `tickets_write` for both (§26.2,
   §26.7). In Alpha, create one open ticket that already describes a goal's work.
2. Create three goal tickets: one spanning both targets in order (Beta after Alpha),
   one spanning both with no order, and one whose owning target is deliberately left
   undecided.
3. Press Propose Plan (`orchestration plan propose --project <owner> --tool claude`, or
   `POST .../planning/propose`). In the drawer tab, answer the tool's first-run dialogs
   as a person would (Claude: workspace trust, then use the `hotsheet` MCP server;
   Codex: skip the update notice, trust the folder, trust the hooks). Let the planner
   finish its turn.
4. Check, with identifiers only:
   - the existing Alpha ticket is linked `observed`, not created again, and every other
     piece of work has one created target ticket with operation id
     `plan-<goal-slug>-<work-key>`;
   - one step per target ticket, the ordered goal's Beta step requiring the Alpha
     ticket (`gates: ci`), and each step's tool or the note saying none was preferred;
   - the undecided goal has exactly one `FEEDBACK NEEDED` note with `CHOICE` options and
     no step;
   - `run list` and `session list` are empty, the audit journal has no `run_dispatch`,
     session or scheduler entry, and `plan show` has `placement_automatic: false`;
   - each goal has a `## Proposed plan` note naming the proposal id.
5. Close the planner's drawer tab (a press while it is open answers `existing`,
   HS2-FDS95D), press again with a new operation id, and confirm that target ticket,
   link and step counts are unchanged, step revisions did not move, no question was
   asked again, and the new notes say `No change from <earlier proposal id>`.
6. Repeat steps 3 to 5 with `codex`. Stop every planner terminal, server and broker
   (including a machine host `hotsheet-mcp` may have started, HS2-JFE7JJ) and remove
   the temporary directories.

Last run (HS2-4RVDJC, 2026-11-17, orchestration stage build): Claude 2.1.311 passed
every check over two proposals, using `hotsheet-cli` because its MCP connection timed
out (HS2-JFE7JJ). Codex 0.167.1 started and read through the MCP tools, but each Hot
Sheet MCP call waited on its own permission request (HS2-MYDER8), so it planned
nothing; its run is open until that is fixed.

### Update Plan and planner questions with a real AI tool (HS2-BFNP45)

Automated tests drive Update Plan and the pushed answer with a fake planner (HS2-190RDX,
HS2-N5BDE4). This check runs the real `hotsheet-planner` skill. Use the setup of
"Propose Plan with real AI tools" above. Worker sessions may be a synthetic tool plugin in
the throwaway home's `plugins/`, allowed as the only tool for each target. That keeps the
planner as the only real AI. A synthetic worker does not join a pool, so register each
worker id (`hotsheet-cli coordination --project <target> register --role worker`).

1. Plan a goal with three target tickets, Start Orchestration, and wait until each step's
   run is `dispatched`.
2. Change the goal so one step's work leaves it and another step gets a new
   prerequisite. Press Update Plan (`orchestration plan update --tool <tool>`). While it
   drafts, confirm the live plan is unchanged and no run is cancelled; the planner passes
   the update id (`--plan-update`) on its readiness writes.
3. When the planner runs `plan update-finish`, confirm `plan show` `update.swap` lists
   the steps as kept, changed and removed, and the unchanged step's run is still
   `dispatched`. The removed step's run should be `cancelled` with `step_removed`, and
   the changed one's with `step_replanned`. Their sessions are wound down only at a safe
   point: a busy session is audited `not_at_safe_point` and keeps running.
4. Open a goal whose owning project is undecided and press Update Plan. Confirm the
   planner claims the goal (Started), adds one `FEEDBACK NEEDED` note with `CHOICE`
   options, releases it, and leaves the update drafting, and that `plan show` lists it
   under `questions`.
5. Answer on the goal ticket through the note form. The answer reports
   `feedback_delivery: sent`. Confirm the planner continues, creates the chosen ticket,
   and finishes the update (`swap.added`).
6. Repeat with `codex`, then stop every terminal and server and remove the temporary
   directories.

Last run (HS2-BFNP45, 2026-11-27, `main` build, Claude 2.1.326 as planner, synthetic
worker tool): Claude passed steps 1 to 5. The swap kept 1 step, changed 1 and removed 1.
The two runs were cancelled `step_replanned` and `step_removed` at the swap. Their busy
synthetic sessions were refused wind-down as `not_at_safe_point`, so wind-down was not
seen completing. The answer was delivered and the update finished with the new step
added. Claude shows each push as "another Claude session"'s message (HS2-KNRRCF).

On 2026-12-13, four macOS controls passed on main revision
`576ffb01229823eeb561889f60d66c4241923125` in Nextest
`2b622eaa-6f3d-4e8e-82a7-0209af5032d4` with zero retries. A rebuilt loopback
server verified draft isolation and swap, retention of the unchanged run,
delivery of the planner's answer, and a synthetic worker reaching a safe point
and shutting down. These controls used a synthetic tool.

Later on 2026-12-13, signed-in Codex 0.177.3 used Hot Sheet's built-in isolated
launcher on the same Mac. The trial used a rebuilt loopback server at
`576ffb01229823eeb561889f60d66c4241923125` and the web client at
`f534bdd3c94e9d5709f407ebc9d0549ff1c51cdd`. The planner proposed three existing
synthetic tickets. After the synthetic workers registered and acknowledged their
tickets, all three runs reached Dispatched. Pressing Update Plan in Chromium
reused the same planner and left all three live run IDs dispatched while the
draft opened. Codex applied the swap. One run stayed dispatched and the two
others recorded `step_replanned` and `step_removed`.

The next update asked which target should own a new synthetic ticket. The
goal-ticket form reported `feedback_delivery: sent` to the same planner, which
read the answer and requested the Alpha write. The permission card's Allow Once
approved that operation. The planner was idle after asking, so the operator
sent one continuation message after approval. Codex used the approved operation
once, finished the update, kept the two existing steps and added one Alpha
ticket. HS2-REMFB3 tracks notifying the requesting planner when that separate
permission decision settles. The fixture launched only one live AI session.

### A plan template applied with a real AI planner (HS2-A4RVYA)

Automated tests run the planner as a fake agent and check that applying a template
opens one goal with the brief and starts the planner once; they cannot judge how a real
planner adapts the brief (§26.32). Use the setup of "Propose Plan with real AI tools"
above (throwaway home, Alpha and Beta bound, `tickets_write` remembered for Alpha only),
with one open Alpha ticket that already describes a template step's work.

1. Check in a template with a `text` input, two `target` inputs, a search-first step in
   Alpha, a `create` step in Beta after it (`gates: ci`), and a `boolean` input whose
   `when` drops a third step (`orchestration template set --file <file>`), then
   `template validate` a broken copy and confirm it names the problem.
2. In the Orchestration view press Use Template…: Apply stays disabled until the text
   input is filled; the summary shows Alpha's ticket writes as allowed by a remembered
   rule and Beta's as asking; switching the third step's boolean off drops it.
3. Apply with Claude. In the planner's tab answer the tool's first-run dialogs. Check,
   with identifiers only: one new goal tagged `orchestration-template` whose details
   hold the brief; the existing Alpha ticket linked `observed` and named as found by
   search, with one `FEEDBACK NEEDED` note holding a `CHOICE` to keep it or create a
   new ticket; the Beta ticket created under `tpl-<operation id>-<step key>` after a
   permission request on the card; the Beta step requiring the Alpha ticket with
   `gates: ci`; no step for the dropped one; `run list` and `session list` empty.
4. Answer the `CHOICE` with Create a new ticket: the pushed answer makes the planner
   create the Alpha ticket and move the step to it.
5. Apply again from the CLI with the same operation id (`template apply ...
--operation-id <id>`): it answers `existing`, and no goal or planner is added. Edit
   the template and confirm the goal's brief is unchanged.
6. Repeat 3 to 5 with `codex`, then stop every planner, server and broker and remove the
   temporary directories.

Last run (HS2-1P0R0P, 2026-11-27, `main` build, Claude 2.1.326, placement Manual): the
per-template Wait for accept setting (HS2-36XDDX) was not in the build, so the plan
waited for Start Orchestration. Step 2 was checked through `template preview`, not the
dialog. Claude passed steps 1, 3 and 5. The new goal held the brief, the existing API
ticket was linked `observed` and named as found by search, one `FEEDBACK NEEDED` note
held the reuse `CHOICE`, the dropped step had no step, and nothing was dispatched. The
Web create waited on its permission request; nobody answered it, so the Web step was
never defined. Step 4 failed: the answer was not pushed because the goal stays Not Started
(HS2-A1M4KN). A second Propose Plan press then created the API ticket under
`tpl-<operation id>-api` and moved the step.

On 2026-12-20, signed-in Codex 0.179.0 passed the remaining Codex trial on macOS using
the isolated native launcher, the server at `72cb8e2f58e6f157b2adb48b81e7c54b3a7fe0e2`,
and the web client at `e16e578cd3c55e476d8fa0a42dd407f9c1107ab7`. Three synthetic
projects used separate stores. CLI validation of the broken copy reported
`step_after_unknown` and `target_unknown`. The actual Chromium dialog disabled Apply
until the required text was filled, showed remembered Alpha writes and prompted
Beta writes, and omitted the false boolean contract step. Applying opened
ORC-C9P11V with the immutable brief. The real planner found and linked ALP-42EHHA
as observed, defined its step, and recorded one reuse question and a Proposed
plan note. The permission card granted the exact Beta write once. The Not Started
goal's answer returned `feedback_delivery: sent` to the same planner, which read the
answer and created ALP-VPYAS9 and BET-PP24C5 under the template operation's
`-build` and `-docs` suffixes. The old Alpha step was removed, its observation
retained, and the Beta step required the new Alpha ticket with `gates: ci`. Two
steps remained, with no dropped step, run or placed session. CLI replay returned
`existing` with the same goal and terminal. Editing the template to version 2 kept
the original goal brief byte-identical. The synthetic person's other MCP
permissions were granted once for the reviewed operations. All owned planner,
server and browser processes stopped, and the isolated authentication copy was
removed. The current Claude live permission and pushed-answer cases remain open
because its weekly quota was exhausted.

### Milestone prerequisites in templates (HS2-QPY06D)

Use synthetic milestones in the bound Alpha and Beta projects. Author a template
step that waits for Alpha's members to finish with CI and for Beta's milestone to
close as completed. Change the Project input and check the new project in the
preview. Apply with a real planner and verify it defines both plan prerequisites with
the same projects, rules and gates. Save that goal as a template with Project inputs,
then verify the preview and reopened editor preserve both milestones.

### Triggers with a real CI provider and a second machine (HS2-KXKA7X)

Automated tests fire schedules at chosen instants, judge watch Jobs by hand and run the
target on the same machine; they cannot show a real provider's runs, a real second
machine or a person's reading of the review (§26.33). Use throwaway homes, synthetic
projects and a scratch GitHub repository with a `ci.yml` workflow that a commit can make
fail; never a customer project.

1. With the orchestration project and a target bound (on this machine, then on a paired
   second machine), check in a template whose step targets that project. Create a
   `branch_ci_failed` trigger on `main` (`orchestration trigger set --file <file>`) and
   read `trigger review`: watching never asks, ticket writes ask (or show the remembered
   rule), push and deploy are unchanged.
2. Push a failing commit to `main`. Within the Job monitor's back-off the Dry Run trigger
   records one Would Have Run entry naming the commit and run; re-run the same workflow
   run and confirm the redelivery shows as already handled, not a second entry.
3. Turn it On in the Triggers dialog and push another failing commit: one goal ticket
   opens and the permission card asks for ticket writes in the project. Push a third
   failing commit while the goal is open: the history shows one skipped run.
4. On the second machine, confirm the watch Job ran there (`job list`) with that
   machine's credentials, and that a trigger naming a repository its checkout does not
   name shows a warning and one notification, with no Job.
5. A schedule trigger every five minutes with Start placement: leave the computer
   asleep across two slots and confirm one run with "missed" on wake. Stop every server
   and remove the temporary directories.

### Orchestration end to end with real tools and hosts (HS2-2EY9DP)

The end-to-end scenarios (§26.23) run fake AI tools, a loopback GitHub Actions
provider and two servers in one process on macOS. These checks need what they cannot
have. Use throwaway `HOTSHEET_HOME` directories, synthetic projects and a scratch
GitHub repository; never a customer project.

1. **Two real machines.** Pair a second machine (Linux, then Windows) with
   `hotsheet-cli remote register` over mTLS and declare one of its checkouts as target
   B, with this machine's checkout as target A (§26.2, §26.7). Store a policy with
   `placement.automatic` and the real `claude` tool on A and `codex` on B.
2. **The loop.** Plan B after A with `--gates ci` (§26.15). Confirm a session appears
   in this machine's drawer for A, takes up its worker role and claims A's ticket.
   Push a commit for A to the scratch repository and link its CI gate with
   `orchestration gate link` (without `HOTSHEET_GITHUB_API_URL`). Confirm the gate
   goes green from the real workflow run with no further command, B's step becomes
   `confirmed`, and a session appears in the other machine's drawer for B.
3. **Outage and restart.** Disconnect the second machine's network while its session
   works B: `run status` shows `unreachable` and `stale`; reconnect and confirm the run
   catches up. Restart this machine's server while B is worked: no second session
   starts on either machine.
4. **Lost access.** Unbind B as a person: `run sync` answers `target_unavailable`,
   and nothing starts or stops on B. Bind it again and let B finish; confirm both
   sessions are wound down after `idle_minutes`.
5. **Windows host.** On a Windows target, confirm the session starts in the target
   checkout (its PTY and process handling differ, HS2-2R32SD) and that capacity
   reports `null` memory and CPU (§26.10) without blocking admission when the owner
   set `allow_unknown`.
6. Stop every session as a person with `--force`, unbind both targets, delete the
   scratch repository's workflow runs and remove the temporary directories.

### Project Time Zone setting (HS2-SZF152)

Automated: `clients/web/tests/project-time-zone.spec.ts` (persist, reload, refusal, live hosted and headless changes,
hand-edited value, captures at 1440, 1100, 390 and 1440 px in both schemes). This checks the parts a
spec does not: the real desktop app and type-ahead in a long list.

1. In the desktop app, open Project Settings › General. **Time Zone** reads "UTC" in a new project,
   whatever the computer's own zone is.
2. Open the select and type "ber": the list moves to Europe/Berlin, labeled with its current offset.
   Choose it; `.hotsheet2/settings.json` now holds `"time_zone": "Europe/Berlin"` and `git status`
   shows it as a change to commit.
3. Run `hotsheet-cli settings set time_zone Asia/Tokyo --scope local`: it is refused
   (`time_zone_shared_only`) and nothing changes.
4. Change the computer's time zone and reopen the app: Time Zone still reads Europe/Berlin.

### Settings › Ticket guidance reaches a live AI tool (HS2-6HNKGA)

Automated coverage proves the REST ticket payload. This check proves that an AI tool actually reads the guidance.

1. In Project Settings › Ticket guidance, edit **Bug**, enter a recognizable synthetic sentence, and **Save To** Only on this machine.
2. Create a Bug ticket, move it to Up Next, and start an AI session on it.
3. Ask the tool what standing guidance the ticket carries. It should quote the sentence, which also appears under the ticket in `.hotsheet2/worklist.md`.
4. Use **Turn Off for This Project** on Bug, then regenerate the worklist. Confirm that the guidance is gone and that the shared `.hotsheet2/settings.json` is unchanged.

### Settings › Automation with a live AI tool (HS2-Q60S9A)

Automated tests cover the rule list, dialog and writes; this checks a rule against a real AI session.

1. In Project Settings › Automation, add a rule (Then: Start an AI Session with Instructions) with
   When `type:bug` and instructions that set a tag. Create a bug and confirm an AI session claims
   it, the tag arrives, and a note from `hotsheet-automation` says the rule started the session.
2. Right-click the rule and choose **Turn Off** (HS2-549969); its row shows **Off**. Create another
   bug and confirm nothing changes. On a phone or tablet, tap the row and use the toolbar "…"
   instead: it opens the same menu.
3. At wide, medium and narrow widths, then wide again, in light and dark: open Edit…, switch Then
   between both actions, and confirm the typed name stays and nothing is saved until Save Changes.

### Automatic grouping of new tickets with a live AI tool (HS2-FN018Q)

Automated tests drive the grouping turn with a scripted reply; this checks a real default AI tool.

1. In a project with a drivable default AI tool and at least two existing groups, confirm Project
   Settings › Automation shows the built-in **Group new tickets** rule checked (HS2-Q60S9A).
2. Create three tickets: one in the app, one with `hotsheet-cli new --title "…"`, and one that
   already has a group (`--group <name>`).
3. Within about 30 seconds, the two ungrouped tickets gain fitting groups (an existing group, or a
   new short name), each written by `hotsheet-auto-group`; the pre-grouped ticket is unchanged.
4. Create ten tickets in quick succession with the CLI. They are grouped by one turn (one usage
   entry), not ten.
5. Uncheck the setting, create a ticket, and confirm it stays ungrouped.
6. In Project Settings › AI tools, add a second installed provider as a backup,
   move it up and down, and remove it. Repeat at wide, medium, and narrow widths,
   then return to wide. Confirm the primary and each provider's saved model,
   effort, and permission mode survive every reorder.
7. With automatic grouping on, make the first configured tool unavailable
   (for example, use an account whose subscription limit is reached) while the
   backup can answer. Create one synthetic ticket. Confirm the backup groups it
   once and the server log names the backup without ticket content. Restore the
   first tool afterward.

### Automation instructions rules start a live AI session (HS2-V34WMB)

Automated tests replace the launcher or use a synthetic tool; this checks a real default AI tool.

1. In a project with a drivable default AI tool, set one rule:
   `hotsheet-cli settings set automation_rules '[{"id":"intake","name":"Split new bugs","when":"type:bug","action":{"kind":"instructions","instructions":"Split this ticket into two smaller synthetic tickets, link them as follow-ups, then complete it."}}]'`.
2. Create a synthetic bug and a synthetic task with `hotsheet-cli new`.
3. Within about 30 seconds an AI session claims the bug, with a note from `hotsheet-automation`
   that the rule **Split new bugs** started it "with the rule's instructions". The session
   creates the two follow-ups and completes the bug: work beyond priority, tags and Up Next. The
   task is untouched.
4. Repeat with `"mode":"terminal"`: a visible AI terminal named "Split new bugs · <slug>" opens.
5. Try to save a rule with empty instructions, or with the id `group-new-tickets`. The command is
   refused and the stored rules are unchanged.
6. Remove the rules with `hotsheet-cli settings unset automation_rules`.

### Built-in automation rules with a live AI tool (HS2-FK6PBA)

Automated tests replace the launcher; this checks what each built-in's session actually does.
Use synthetic tickets only.

1. In a project with a drivable default AI tool, open Project Settings › Automation. The six
   built-in rules follow Group new tickets, each row showing **Off**. Create a synthetic ticket: no rule
   note appears.
2. Turn on **Choose a milestone**, or run
   `hotsheet-cli settings set automation_built_in_rules '["built-in-choose-milestone"]'`.
   Create a ticket without a milestone: a `hotsheet-automation` note names **Choose a milestone**; the session sets a fitting open milestone with a short note,
   or leaves it unset with a FEEDBACK NEEDED note naming two. The ticket stays Not Started.
   Then turn on **Choose a priority** (HS2-7B9CN6) and create two default-priority tickets: a
   clear production outage and a vague idea. The outage's priority is raised with a note
   explaining why; the vague one stays default with no note. A ticket created at high priority
   starts no Choose a priority session.
3. Turn on **Check the category** and **Find duplicates and related tickets**. File a bug report
   as a feature, close in wording to an open ticket: the category is corrected with a note, and
   one note lists the similar ticket. Nothing is closed or merged.
4. Turn on **Investigate right away** and create an investigation ticket: the session claims it,
   writes findings, files follow-ups and completes it. Its row says it costs more.
5. Turn on **UX review intake** and send a UX review from the review tool: one ticket per finding
   with its capture, and the intake is completed with the slugs. The splits start no intake
   session of their own.
6. Customize… a built-in, change its search, and Save Changes: an ordinary rule with that text is
   added; the built-in's switch is unchanged.
7. Turn every built-in off again (`hotsheet-cli settings set automation_built_in_rules '[]'`).

### Automation session rules start a live AI session (HS2-DFC0T3)

Automated tests replace the launcher, or use a tool that is not installed; this checks a real one.

1. In a project with a drivable default AI tool, add an AI command (Settings › Commands) whose
   prompt asks the AI to add a note saying it ran. In Settings › Automation, add a rule: When
   `tag:auto-session`, Then _Start an AI Session with a Command_, that command, Background.
2. Confirm **New Terminal** is shown disabled with its reason, and that program and shell
   commands are not offered.
3. Create a synthetic ticket tagged `auto-session`. Within about 30 seconds it is claimed by an
   AI session, gains a `hotsheet-automation` note naming the rule, command and tool, and the AI's
   own note follows.
4. Set the rule's AI tool to a tool that is signed out or unavailable and create another tagged
   ticket. It gains a note that the rule could not start a session, with a reason, and stays
   unclaimed.
5. Delete the rule.

### Machine-wide WebKit slots across sessions (HS2-M6TZB5)

The automated suite proves the pool with stand-in processes. The IOSurface limit itself cannot be
tested safely, so check the real pattern by hand on macOS:

1. From two separate terminals, ideally in different worktrees or repositories, start local WebKit
   runs at the same time, for example `npx playwright test tests/terminal-safari.spec.ts` in each.
2. While they run, `hotsheet-cli resource list browser-engines` shows at most `HOTSHEET_WEBKIT_SLOTS`
   (default 2) holders, and `ps -axo command | grep -c 'WebKit.*Playwright'` stays within that many
   browsers.
3. A third run waits instead of starting a browser, then starts when a slot frees.
4. Over the following days, no WindowServer `IOSurface creation failed` abort coincides with
   concurrent WebKit runs.

### WindowServer incident recording (HS2-WQSFQ0)

From the web package on macOS, choose a new file in a private directory on the
local disk. Run the recorder from a configured login shell before beginning a
browser workload. The example records one hour with a five-second interval.

```sh
node scripts/record-windowserver.mjs --output ~/hs2-incident.jsonl \
  --seconds 3600 --interval 5 --ticket HS2-6ABXQJ --engine webkit --workers 1
```

1. Confirm the first rows contain a run UUID, UTC time, host uptime,
   WindowServer PID and numeric IOSurface count. Memory free percentage is a
   separate field. An unavailable sensor reports `null`. If sandbox policy
   denies uptime, confirm the other readings and closing record are written
   with a null uptime field (HS2-MAWKMP).
2. Compare the process IDs and sample times with the Playwright launch and
   close times. For a known WebKit claim, add `--reported-slot webkit-1` using
   the actual resource name. Confirm ownership with
   `hotsheet-cli resource list browser-engines`. The option annotates the
   recording with the existing slot name.
3. Stop the foreground recorder with Ctrl+C or allow it to finish. Confirm
   the JSON Lines file is private and ends with the stop reason. Try the
   same filename again and confirm the recorder refuses to overwrite it.

Each sample is synchronized to disk. A sample is marked when the counter
reaches 45,000 or grows by at least 2,500 objects since the previous sample.
The recorder stops at the requested duration or its 64 MiB sample limit.
It records process IDs and browser families without command lines, document
content or captures. The Playwright WebKit browser application and its WebKit
helpers are counted under WebKit (HS2-CQ7B7C). An appearance or exit means the
PID changed between observations. Short-lived processes can fall between samples. Use the
IOSurface counter for host totals and process metadata for timing correlation.
Recognized WebKit GPU, networking and web-content helpers carry a role derived
from their executable basename (HS2-XSYJAC). A fixture can check those three
roles with synthetic process rows. On macOS, compare the recorded role counts
against the recognized basenames in a contemporaneous process listing.

To collect Playwright attempt times with tracing off, use the progress reporter
from the web package (HS2-V5AJV9, HS2-SZ9NE2). The output contains UTC times and
relative spec locations. Set `HOTSHEET_PLAYWRIGHT_PROGRESS_DIR` to keep each
local invocation in its own private subdirectory. Each explicit `--reporter`
override still selects the reporters for that invocation.

```sh
event_dir="$(mktemp -d)"
HOTSHEET_PLAYWRIGHT_PROGRESS_DIR="$event_dir" \
  npx playwright test tests/contracts.spec.ts --grep "client contracts accept real ticket and replay responses" \
  --workers=1 --retries=0 --trace off
node scripts/report-windowserver.mjs --recording ~/hs2-incident.jsonl \
  --progress "$event_dir"/playwright-*/progress.jsonl
```

Select the intended spec for a real browser run. A spec’s explicit screenshot
steps still run with tracing off. Pass `--progress` once per timeline when
several runners overlap. Confirm each alert or IOSurface release of at least
2,500 objects shows the interval between adjacent recorded samples. Releases
carry a negative `iosurfaceDelta` and set `iosurfaceReleased` (HS2-GFRQ7B).
Repeat the report with `--min-release 500` to include drops of at least 500
objects. Confirm alerts and PID changes appear in both reports (HS2-N8XBY7).
For a PID change across missing process samples, compare
`windowServerPidGap.previousObservedAt` and `after.timestamp` for the
observation window and check the missing sample count (HS2-Z1R5GP). These
bounds also cover the Playwright attempt lookup. The IOSurface delta still
uses the adjacent samples under `before` and `after`.
Compare its IOSurface counts and browser matches with the listed attempt
times. A missing attempt end remains explicit. A recording with no closing
row can still be inspected. Overlap narrows when to look for corroborating
evidence, while IOSurface ownership remains a separate observation.
Each incident's `webkitExits` lists WebKit PIDs sampled disappearing between
the adjacent observations, with a null role for unrecognized helpers or
legacy process entries.
An empty list means no WebKit exit was sampled. A null list means transitions
were unavailable. Recordings without the transition field omit the exit list.

For display sleep or wake evidence, build the read-only helper once using
Xcode Command Line Tools (HS2-HTSFNF). Give the recorder its explicit path.
The helper reads [CoreGraphics display state](<https://developer.apple.com/documentation/coregraphics/cgdisplayisasleep(_:)>)
and emits only online and asleep display counts.

```sh
capture_dir="$(mktemp -d)"
xcrun clang -Wall -Wextra -Werror -framework CoreGraphics \
  scripts/windowserver-display-state.c -o "$capture_dir/display-state"
node scripts/record-windowserver.mjs --output "$capture_dir/incident.jsonl" \
  --display-probe "$capture_dir/display-state" --interval 5 --seconds 3600
```

Use the trusted helper built above. In a disposable macOS session, observe an
asleep sample, wake a display, and check that its asleep count decreases in
the next sample. Compare the interval with the host power log. If the helper
does not return a count, the recorder writes `displayState: null` and keeps
sampling. The offline report carries available display counts into each
incident's before and after samples. A headless execution context may report
zero online displays.

To compare GPU allocation with IOSurface usage on supported Apple silicon
hardware, build the read-only AGX helper and pass its path explicitly
(HS2-93325Y).

```sh
capture_dir="$(mktemp -d)"
xcrun clang -Wall -Wextra -Werror -framework IOKit -framework CoreFoundation \
  scripts/windowserver-gpu-allocation.c -o "$capture_dir/gpu-allocation"
node scripts/record-windowserver.mjs --output "$capture_dir/incident.jsonl" \
  --gpu-allocation-probe "$capture_dir/gpu-allocation" --interval 5 --seconds 3600
```

The helper reads the private AGX `Alloc system memory` statistic when exactly
one matching accelerator exposes a numeric value. The recorder keeps only
`gpuAllocatedSystemBytes`. Unknown hardware, denied or failed reads and malformed
values produce null. Older and opted-out recordings omit the field. The offline
report carries the value into each before and after incident sample when present.
The count represents aggregate allocated system-memory bytes. GPU capacity, memory
pressure and process ownership require separate evidence.

On each capture host or execution context, confirm that holding a small, known
Metal buffer increases the reading and releasing it returns to baseline. Check
that the IOSurface count is independently available. Retry the recorder with a
missing helper, and confirm it continues sampling with a null allocation value.

For a suspected sleep or logout unmount stall, add `--mount-history`
(HS2-X9FFCB). Compare `bootSessionId` and UTC timestamps with the retained
Disk Arbitration diagnostics. The first sample and later inventory changes
contain `mountHistory`. Each inventory retains up to 256 BSD disk identifiers,
known filesystem types, coarse mount scopes and counts for other mounts
and omitted devices. It omits volume names, full mount paths and share names.
A null value marks sensor unavailability. BSD identifiers are specific to
the observed boot and can be reused. The cached query takes no path operands
and does not refresh space data on mounted filesystems. A stalled unmount can
leave the same entry present, so correlate it with the unmount logs.

Check the first mount snapshot without attaching or disconnecting any real
volumes. Confirm stable samples omit the inventory and that the output is
private. Use `record-windowserver.test.mjs` for the synthetic attach,
detach, unavailability and recovery checks.

Run through an existing headless supervisor when recording across a GUI
logout. Installation and real logout or reboot persistence still need
verification. The latest flushed records remain readable if the recorder
is interrupted before it can write its closing record. Sampling the
WindowServer task stack requires additional privileges on the measured host.
HS2-NP6896 tracks that verification alongside logout and restart behavior.

### macOS screen saver with the real engine (HS2-MZM988, HS2-P01KTG)

The hosting check (`clients/macos-screensaver/check.sh`) renders the saver view in a normal window, so it
cannot show what the sandboxed `legacyScreenSaver` engine allows. On a Mac you are sitting at, verify the
engine-specific parts by hand. The saver takes over the display and a key press ends it.

1. `npm run build:saver` in `clients/web`, then `clients/macos-screensaver/build.sh`, then
   `hotsheet-cli screensaver install --bundle clients/macos-screensaver/build/HotSheet.saver`.
2. `hotsheet-cli screensaver status` reports it installed. In System Settings > Screen Saver choose
   Hot Sheet. If the status line says the password is not required, turn it on in System Settings > Lock
   Screen ("Require password after screen saver begins or display is turned off").
3. With a Hot Sheet server running and a claimed ticket, confirm
   `~/Library/Containers/com.apple.ScreenSaver.Engine.legacyScreenSaver/Data/Library/Application Support/HotSheet/standby-snapshot.json`
   appears within a minute and its `written_at_ms` advances each minute.
4. Start the saver from the Screen Saver pane's Preview, and then by letting the Mac idle. Confirm it shows
   the same screen as standby with this project's name and state, the clock, and a "live" freshness line.
5. While it shows, claim or release a ticket. Confirm the row and gauge change without restarting the saver.
   On a short display (a laptop scaled to about 800x500 points, HS2-D9F3CA) with two projects needing
   attention, confirm both amber callouts, both rows, and the freshness line are fully visible.
6. Quit Hot Sheet. Within about three minutes the freshness line reads "connection lost".
7. Press a key. Confirm macOS asks for the account password when the delay has passed, and that the saver
   ends after a correct one.
8. `hotsheet-cli screensaver uninstall`, then confirm the snapshot file stops appearing.

Record the macOS version and the result.

### Upstash claim backend against a real database (HS2-K9J1RK)

The Lua scripts of the Upstash claim backend (`docs/36` §36.17) run only against real Redis here;
CI uses a fake that applies their contract. Run this after any change to
`crates/hotsheet-resource-claims/src/upstash/scripts.rs` and before relying on a new database.

1. Create a dedicated, disposable Upstash Redis database. Never use one that holds other data.
2. From the repository root, run `HOTSHEET_TEST_UPSTASH_URL=<REST URL> HOTSHEET_TEST_UPSTASH_TOKEN=<token>
cargo nextest run -p hotsheet-resource-claims --test upstash_live`. Both tests must pass: the
   conformance suite, then a release waking a parked waiter in under 20 seconds with a larger
   fencing token.
3. Through the CLI, with a throwaway `HOTSHEET_HOME`: `hotsheet-cli resource backend add up --kind
upstash-redis --setting url=<REST URL> --setting prefix=manual`, then
   `hotsheet-cli resource backend secret up token` (token on standard input) and `resource backend test up`
   (expect `ok: true`). Bind a namespace (`resource namespace bind vms --backend up`).
4. From two terminals, `resource acquire vms/one --duration 30s` in the first and `resource acquire
vms/one --duration 30s --wait 60s` in the second; release the first and confirm the second acquires
   within a second or two with a larger `fencing_token`. Repeat with the first left to expire.
5. Watch the database's command count while a wait is parked: it must not climb on a timer.
6. Record the date and the Upstash plan in the ticket. Flush the database when done: each run leaves
   its fencing counters and name sets (claim keys expire on their own).

### Interrupted scheduled AI turn (HS2-NR0VRF)

In an isolated project with a synthetic scheduled AI command, stop the host after it
accepts the provider turn, then restart it. Confirm the same qualified occurrence
ticket remains available, its history says `delivery_uncertain`, and its note asks
for inspection of that ticket and the provider session. The scheduler must not send
the prompt again. Inspect the session transcript and ticket activity before a person
or agent deliberately resumes any unfinished work. A normally completed scheduled
turn should retain `delivered` with `turn_completed: true` after restart.

### Ably remote-change connection against the real service (HS2-BWJWWX)

CI uses a scripted fake of Ably Realtime on loopback. This checks the real TLS handshake, the
protocol constants and the GitHub to Ably webhook path (`docs/37` §37.9). Use a throwaway Ably app
and a repository you can push to. Never use a key that can publish or manage the app.

1. In Ably, create an app, an API key with only the subscribe capability on one channel
   (`repo-events`), and an incoming webhook integration that publishes to that channel. In the
   repository, add a webhook for push events to the integration URL (content type JSON).
2. With a throwaway `HOTSHEET_HOME`: `hotsheet-cli remote-change connection add shared --plugin ably`,
   `connection secret shared` (key on standard input), `connection test shared` (expect `ok: true`).
   A wrong key must fail with `auth_failed` and the output must not contain the key.
   HS2-3FY66R: the Ably app's request log (or a capturing proxy) shows a token request,
   `POST /keys/<name>/requestToken`, with Basic auth and then a realtime connect whose query has
   `accessToken` and no `key`. Base64-decoding the issued token's capability, or listing it in Ably,
   shows subscribe on exactly the bound channels.
3. Bind a checkout or store: `bind checkout:<id> --connection shared --channel repo-events --repository
<owner/name>`. Start a server (or the hub in a test harness) and confirm the connection reads
   `connected` and the bound source is asked to recheck once.
4. Push a commit to the bound branch: within a few seconds the source receives one change hint naming
   the ref and the new tip. Push to a tag and to a branch the binding does not follow: neither is
   delivered. Redeliver the same webhook from GitHub: it is not delivered twice.
5. Disable the network for a minute and restore it: health shows `reconnecting` with a growing delay,
   then `connected`. Push a commit while the network is off: after the reconnect the connect URL
   carried `resume`, the push arrives once (replayed from the channel serial) and no recheck is
   asked when every channel came back `RESUMED`; otherwise every bound source is asked to recheck.
   Keep the network off longer than the connection state TTL (two minutes by default): the
   reconnect is fresh and every bound source is asked to recheck.
6. Token renewal (HS2-3FY66R): keep a connection open for 25 minutes. At about 22.5 minutes
   (three quarters of the 30-minute token) the request log shows a second `requestToken`, the
   connection stays `connected` with no reconnect, and a push after it still arrives. This
   confirms that the REST host for the default endpoint is `main.realtime.ably.net` and that the service accepts
   the `AUTH` message.
7. Revoke the key in Ably: health becomes `auth_failed` and the connection stops retrying.
8. Record the date and the Ably plan in the ticket.

### Milestones workspace and inspector (HS2-NSVKGE)

Use synthetic milestones and linked tickets. Open **Project Settings → Milestones** (the project
sidebar has no Milestones entry since HS2-5528EM), check the shared order and the **Closed
Milestones** disclosure, and select a card.
Inspect the workspace and right rail at 1440, 1100, and 390 px in light and dark. Return to wide
and confirm that selection, disclosure, and focus affordances still work. Check the narrow
inspector's Back action and type a long title to inspect wrapping.

Create a milestone from the header and edit its title, optional description, and due date.
Verify a failed edit preserves the draft. Check **Show Tickets**, double-click (edits), the card's
context menu, and keyboard access through the inspector toolbar. Open a signal's ticket and confirm it is
the one named by the row. On a trackpad and on a phone, swipe the Blocked, At Risk and Needs
Answers columns and confirm each swipe settles on a column, the counts match the cards, and the
whole inspector scrolls vertically (HS2-MSQQVP). In Safari, switch between two large milestones
repeatedly and rapidly; no plain title-and-reason item may flash before the cards (HS2-F4GWJY). Close with open tickets, try leaving them in place, reopen, then close
and move them to another open milestone. Delete after confirmation and check that tickets remain.
With Settings → Milestones open, change a member and rename the milestone through the CLI. Check
that the roll-up and title update through the existing change stream.

On a disposable Git checkout, have a hook refuse publishing a milestone. Check that the warning
appears above the Milestones list at wide, medium, and phone widths. Clear the refusal and verify
the warning disappears when publication recovers.

### Live milestone thresholds (HS2-ZAF8AV)

In a disposable checkout, start a milestone member without a live claim and open that
milestone's inspector. Set `stale_hours` to `0` in the shared threshold setting through HTTP
or the CLI. Keep the inspector open and check for the new At Risk signal. Write an equivalent
threshold object and check that the view stays steady. Reset to defaults and check that the
signal clears. Apply the same effective change through a Git settings checkout and repeat a
CLI edit in a local folder checkout. Check wide, medium and phone layouts and return to wide.
Initialize Git in the same disposable folder, then reopen it. Switch branches through
Git and confirm the open project shows the new branch. With the milestone inspector open,
write the same thresholds again, then change them and check for one refresh.

### Project milestone Settings (HS2-VNQ4AS)

Open **Project Settings → Milestones** with at least three synthetic milestones, one closed. Check the
cards, the top-right pin toggle and the right-sidebar inspector at 1440, 1100 and 390 px, then return
to wide, in light and dark (HS2-0QGM8S). Pin and unpin a card independently of its position and of its
selection. Double-click a card to edit it. Open a card's menu by secondary click, by Shift+F10 and with
a long press on a touch device; use Move Up/Move Down and Delete…. Drag a card above another, then
move the focused card with Alt+Shift+ArrowUp/ArrowDown; check the insertion line while dragging and
that the order persists after reload (HS2-V89JFR). Reload and switch checkouts
and confirm each project's values. While Settings remains open, change the shared order from a
second session. Confirm both sessions see the order while their authenticated viewer pins stay private.

### Shared AI Work Focus (HS2-6HP49D)

In a synthetic Git-backed project, create two open milestones, a third to close, and Up Next
tickets in each of the first two milestones and without a milestone. Pin a different milestone
personally. In **Project Settings → Milestones**, select one or several milestones in
**AI Work Focus**. Change the draft through zero choices and then restore another choice. Confirm
that the shared setting changes only on **Apply Focus**, once per applied set. Discard an edit,
reload, and verify shared selection and personal pins independently. Set the scope from a second
session while the pane is open; verify live refresh or an explicit conflict with a retained draft.
During a failed read/save, verify the confirmed value and draft are preserved and Apply refuses
an unsafe change. Close a selected milestone and verify its ID remains visible, new work fails
closed, and **Repair Selection** stages a change that takes effect only after Apply. Finally
apply an empty set and verify unrestricted admission.

Open Workers with a registered integrator and an outside-focus tentative plan. Confirm the
source's focus names and excluded count match the authoritative worker snapshot, and that
blocked work gives a readable reason. Change the shared focus from another session while
connected, then during disconnect/reconnect; verify updates through the existing push stream
without extra periodic worker reads. Try a refused AI claim and an eligible claim, then release
it. Check that clearing focus removes the banner and a failed source never presents stale focus.
Inspect the real settings and worker states at 1440, 900, 390, then 1440 px in both color schemes,
including unavailable selection, popup/keyboard operation, readable wrapping and overflow.

### Milestone focus in ticket views (HS2-HC6CVE, HS2-FTX6RC)

Use synthetic milestones with distinct due dates, one undated milestone, and one closed milestone
that stays pinned. Pin several of them in **Project Settings → Milestones**. In List View, check
that Queue and Backlog show one lane per open pin, latest due date first, then **Other Milestones**;
Archive adds the closed pin's lane. Drag a ticket onto a lane and confirm its status does not change.
In Queue's Columns View, choose **Pinned** and then one milestone, and check the status columns and
counts. Pin and unpin from Settings and return to each view. Reload and confirm the pins and the
chosen focus. Check the strip centered at 1440 px, at 1100 px, and starting at its leading edge
while scrolling sideways at 390 px, then return to 1440 px, in light and dark schemes and in
WebKit and Chromium.

With no pins in a fresh browser profile or a remote tab, check that Queue shows lanes and the
Columns View strip for the three open milestones due soonest, an undated milestone stays out
while three dated milestones are open, and the strip has no **Pinned** choice until something is
pinned (HS2-P7VXRC).

In Backlog, Archive, Trash and a custom view, in both List and Columns View, check the strip above
the lanes or the board. Choose **Pinned** and one milestone in List View and check that only their
lanes remain, without **Other Milestones**; check that Trash and the custom view offer a closed
pin while Queue and Backlog do not. Choose a different milestone in each view, switch between the
views and reload, and confirm each view keeps its own choice (HS2-FTX6RC).

### Ticket row focus across milestone lanes (HS2-Z974RD)

With two dated milestones open, focus a ticket in **Other Milestones** in Queue's List View. Use
its menu with the pointer and then with the keyboard (context-menu key in Chromium) to set
**Set Milestone…**, and check that the row in its new lane shows the focus ring and selection and
that Cmd/Ctrl+Z moves it back without clicking it. Change its milestone from another client or
the CLI while it has focus and check that focus follows; click the search button first and check
that it does not. Repeat at 1440, 1100 and 390 px and after returning to 1440 px, in light and
dark schemes, in Chromium and WebKit.

At 390 px (HS2-ZRP82Y), swipe to **Other Milestones**, long-press a row and use **Set Milestone…**:
the pager turns to the row's new lane. Cmd/Ctrl+Z turns it back. Swipe to another lane, focus a
row and change its milestone from the CLI: focus follows the row but the pager stays put.

### Ticket milestone assignment and due dates (HS2-Y9V4NB)

Open a linked ticket's Timeline and check the milestone title, date, progress, and effective
due-date source. Assign a second milestone, clear the link, and assign again. Set an own date
earlier than the milestone and clear the own date to restore the inherited deadline. A closed
milestone keeps its ticket link and stops setting the effective deadline.

Use the selection menu on tickets with mixed milestone assignments. Set one milestone, undo
the change, and check each original assignment. A source without either capability explains
the unavailable control. Open the composer at 1440, 1100, and 390 px in both color schemes.
The milestone control stays on the Priority row where it fits and uses the full width when
it stacks. Change the choice, reload the open draft, and submit to verify that the stored
ticket has the selected milestone.

### Milestone branch evidence (HS2-6E0H3X)

In an isolated Git checkout, create a milestone with an integration branch and link one
synthetic ticket. Verify the inspector's branch, then change and clear it from Edit Milestone.
Create a commit carrying the ticket slug on the branch. Search with `branch:` and combine it with
`milestone:`; check that unrelated tickets are excluded. Open Repository Status → Commits,
choose the milestone, and check the commit, ticket slug and reachability. Advance the fixture's
remote-tracking default branch to include the commit, refresh, and check **Merged**. Remove the
fixture's cached default reference and confirm **Unknown**. Inspect the report and switch back to
**All Commits** at 1440, 1100, and 390 px, then return to 1440 px.

### Literal ticket text search (HS2-H5RN1C)

In an isolated synthetic checkout, create a ticket containing `hotsheet` and `HS-12`,
and a separate ticket containing `HS-5` and `1234`. Search `sheet`, then `HS-12`:
only the first ticket appears. Clear search to restore both; combine `type:bug AND sheet`
to check the Boolean path. Check the search field and result row at 1440, 800, and
390 px and after returning to 1440 px in both color schemes. The automated
`literal-text-search.spec.ts` exercises the real server and captures these states.

### Jobs in List and Started (HS2-JR20NM)

Use a synthetic isolated checkout and its rebuilt hosting server. Start a reported
Job with nested steps and bounded output through `job report`; do not use customer
output. In List, confirm Jobs precede tickets. In Columns, confirm they precede
Started tickets in the same scroller and do not change ticket counts, selection,
keyboard navigation or drag behavior. A Job-only board must not be covered by the
empty-ticket overlay.

Expand, collapse and reopen a Job; change progress and append output from the CLI.
Confirm pushed changes without periodic Jobs requests, safe literal output, missing
feed-range indication, and no feed reads while collapsed. Output is a closed
disclosure counting lines; it reads the feed only when opened and is absent for a
Job that never wrote output, such as a CI watch (HS2-JYXWZ1). Check cancel support and
server refusals, an HTTP(S) Open action, finished dismissal, lease expiry/stalled,
and hosting-side retention removal. Disconnect and reconnect the browser, restart
the isolated server, and reopen the project; stale replies must not revive removed
Jobs or mix records from different remote hosts with equal checkout ids.

Inspect long titles and output, unknown and measured progress, queued/stalled/failed
states, loading and errors, keyboard focus, light/dark backgrounds, widths 1440,
900 and 390, and wide-to-narrow-to-wide in Chromium and WebKit. Local ETA ticks must
not issue requests. The production JobSummary, JobsList and Job Inspector demos are in
`/ux-demo`. On a merged CI-run Job, the "+N" badge follows the title text inline,
leaving the card's right edge free, and stays whole beside a truncated long title
(HS2-G7YHVY). Check that a Started or Workers card shows how long ago the
displayed Job began on the right of the status line (HS2-WXRQCX). For a merged
card, use the displayed lead Job's start. Confirm a Job without a recorded
start has no label, and a finished Job's label advances without a Jobs request.

Select a Job by click, Enter and Space in the List and the Started column (HS2-XNTFMT).
The row shows as selected and the Job Inspector shows it in the right rail; at 390 it is
pushed as a page with Back. Select a ticket, then the Job, then the ticket again: each
clears the other. Cmd/Shift-click a Job while tickets are selected: only the Job stays
selected. Dismiss the selected Job: the inspector returns to its placeholder. Check that
the step bars line up with the heading and the field text at both edges.

### Project command Jobs (HS2-YT619Z)

In an isolated rebuilt checkout configure a bounded synthetic program that writes
stdout/stderr and can be stopped, a fast nonzero program, and a shell/AI launch.
Select an existing ticket and click the program in Project Commands. Confirm its
queued/running status, its Job row above tickets, no ticket association, and the
same visual and accessible row state after another client starts that command.
Hold the running row to open the existing Job Inspector and expand Output; the
closed disclosure does not read the feed. Stop from the sidebar: Keep Running
preserves the process, Stop Command cancels the exact Job. Run again, stop via the
Job Inspector, and ensure the previous result is not cancelled. A nonzero exit
shows the actual failed status, exit code and bounded output; an absent retained
job has no invented permanent history. Check rapid start/finish, reconnect, removal,
and another project's identical command id. Repeat wide/medium/390/wide in Chromium
and WebKit, inspecting actual sidebar and inspector content, focus, clipping,
color schemes and phone Back. Shell/AI launch history still shows its own records;
older servers without a derived program key keep their existing program output dialog.

### Scheduled shell and program commands (HS2-8J7ZRF)

In an isolated rebuilt checkout configure a synthetic shell command with a
confirmation message and a program command that exits nonzero. Open Settings ›
Commands, select the shell command and choose Schedule…. Confirm Action lists
Use Command Default (Run Command), Run Command and Create Ticket Only, and that
the confirmation shows under Saving Confirms Scheduled Runs only while the
action runs the command. Save an every-5-minutes schedule and leave the app
closed. When it fires, confirm the Up Next ticket, its scheduler claim, the
linked Job row and result note, and that success completes the ticket. Repeat
with the failing program: the ticket stays open with a failure note and the next
slot records a skip. Complete it and confirm the following slot runs. Check the
dialog at wide, medium and 390 px widths and back to wide, in both color schemes.

### Linked ticket Jobs (HS2-4VK4BN)

Start a synthetic Job linked to a ticket's connection/native identity. Confirm its
list/card indicator, then open the inspector and use its header link with keyboard
and pointer. The first Job disclosure receives focus in scrolling content. Expand
output, advance progress and finish the Job; the header and details update together.
Repeat in the reader at wide, medium and narrow widths, then return to wide, in
both color schemes. A long feed must not enlarge the fixed header. Dismiss the last
Job and confirm the header link and summary indicator disappear. Check an unrelated
ticket and an equal native id on another connection: neither inherits the Job.

### Workers System Jobs (HS2-3Y8HQF)

Mount local and remote synthetic projects and open Workers. Confirm one named
System column per host alongside the confirmed zero-worker message when no workers
exist. Delayed or incomplete worker coverage shows loading or unknown beside the
same System columns (HS2-79N4BC). Two checkouts on one host
share a column with project-name sections. Expand identically named Jobs on two
hosts; progress, output and cancellation/dismissal must affect only the chosen
host. Confirm loading/error/empty states, closing and reopening projects, and
stream reconnection without periodic Jobs reads. Inspect wide, medium and narrow
columns, horizontal phone paging, return to wide, and both color schemes. Keyboard
focus and action buttons must remain reachable in the column scroller. Worker
ticket selection and coverage information must still work beside System columns.

### Test-runner Job protocols (HS2-YD292M)

Use an isolated machine home and the rebuilt CLI with the runner commands in
docs/33 section 33.16. Exercise installed nextest JSON-plus version 0.1, the Vitest
reporter and the Playwright reporter with synthetic passing, failing, skipped and
retried cases. Confirm suite counts and progress, ordinary output in the bounded
feed, terminal outcome from process exit and fresh state on explicit retry.
Nextest's `#2` retry suffix and repeated suite boundaries must not inflate counts.
Cancel an active run and confirm its owned process tree ends. Run a clean synthetic
gate through `check.sh --job`, then reuse its receipt: selected checks must appear
up front, reused checks complete, deferred checks skip and changed plans refuse.
ETA requires complete receipt timing estimates or sufficient comparable Job
history. Unknown/truncated protocol data must never create a successful step.

### Loading ticket reader (HS2-5P2WK0)

On the rebuilt desktop app, open a large project, or a slow or remote one. Open a ticket reader
three ways: a list row, a ticket link in Details or a note, and a notification. The reader modal
must appear within about 100 ms, showing the slug, Close, and placeholder fields. It must then turn
into the ticket without the modal jumping. An instant open must show no flash of the loading state.
Press Escape or Close while it loads: nothing opens later. With other readers open, a linked open
stacks above them. In both color schemes, check 1440, 1024, and phone widths, where the phone
pushes the ticket's view at once. On a phone, a slow ticket link pushes a loading view with the
skeleton. Back from it opens nothing later, and the loaded reader replaces it without a jump or
an extra browser Back step (HS2-SJ3CAD).

### Outgoing TLS provider (HS2-C51KNF)

On the rebuilt app, from a network with a corporate proxy or TLS-inspecting middlebox if one is
available: sync a GitHub, Jira, or GitLab connection; send a test email notification over SMTP;
and let an Ably remote-change subscription connect. Each must succeed. The ClientHello now offers
the hybrid post-quantum X25519MLKEM768 key exchange, about 1 KB larger. A middlebox that rejects
it shows as a TLS handshake failure, and rustls does not retry with a smaller ClientHello, so
record the network and endpoint in a bug.

### Continue with the next available provider (HS2-NAR3Y0)

On the rebuilt app, set a default AI provider with at least one backup in Project Settings → AI tools.
Use a real account that is at its usage limit, or a synthetic tool as in
`clients/web/tests/continue-next-provider.spec.ts`. Check each case:

- **The offer.** Send a turn in a drawer AI chat. The Conversation Unavailable banner shows
  **Continue with <backup>** as a secondary pill. The halt popup shows the same action before
  **Open session**. Nothing switches by itself, and the message field still accepts a retry.
- **Continue.** Continue opens a new chat tab named for the backup, which receives the transcript as
  context. The original tab stays, and its banner still offers Continue while the provider is
  limited.
- **Recovery.** Wait past the limit's stated reset time, or add credit outside Hot Sheet and retry
  the original chat. Once the turn succeeds, or the reset passes, the banner, the tab's failure
  indicator and the Continue action disappear without a reload.
- **A terminal limit halt.** A limit halt of an AI terminal offers Continue in the halt popup. It
  opens a new AI shell on the backup; the halted terminal stays. Once the backup's TUI is ready, its
  first message is the halted session's transcript, framed as context only (HS2-7NSYRN). It holds
  only prompts and replies, with no tool output. The backup waits for your next message. The toast
  says "Continued on <backup> with the <tool> transcript.". Continue from a terminal whose tool
  keeps no readable transcript, or onto a tool that cannot take messages. The shell opens anyway,
  and the toast says why it is unseeded.
- **No backup available.** When every provider is limited, the banner has no action.

Check 1440, 900 and 390 widths in both color schemes, in Chromium and Safari/WebKit.

### Drive and refused first turns (HS2-E0QB55)

On the rebuilt app, set a default AI provider (Claude Code, whose stream shows a refusal) with a
backup, and no Drive provider override. Use a real Claude account at its usage limit, or the
synthetic tools of `clients/web/tests/first-turn-fallback.spec.ts`. Check each case:

- **Refused first turn.** Open a new AI Chat from the drawer's + menu (no provider row, no
  Option-click) and send a message. The chat tab becomes the backup's chat, holding the same
  message, the original tab is gone, and one toast reads "Started on <backup>. <default> is at
  its usage limit…". No halt popup, and no unread mark on the conversation button.
- **Drive.** With the default still limited, press Drive. It goes to the backup's idle terminal
  that can take messages if one is open, else to a "<backup> Drive" chat, with the same toast.
- **Not moved.** A chat opened from a named provider row, a Drive provider override, or a limit
  that arrives after the provider already answered or ran a tool shows the failure with Continue.
- **Recovery.** Once the default's limit resets, Drive and new default chats use it again.
- **The Drive button (HS2-99S0ME).** While the default reads Limited, the sidebar Drive button
  reads "Drive with <backup>" before you press it. Hovering shows "Drive with <backup>. <default>
  is at its usage limit…", and VoiceOver reads that as the description. Pick the default as a named
  provider in the options menu: the button names it. Pick Default: it names the backup again. When
  the limit resets (or a later turn succeeds), it names the default without a reload.

Check 1440, 900 and 390 widths in both color schemes, in Chromium and Safari/WebKit.

### Workers view retention (HS2-59B0Z3)

The Workers view is an experimental area (HS2-06BG7M): turn it on in App Settings › Features first.

In a disposable checkout, open Workers with a live idle worker, a stopped worker
whose code handoff is on a parked branch, and a recently stopped worker holding no
work. The idle column and parked handoff should be visible. The parked ticket stays
under **Unresolved** after the ticket is closed, while the recently stopped empty
column leaves immediately. Select the parked ticket, then update the locally
observed remote default branch to include the original or recorded rewritten commit
after its integration gate settles. The parked worker leaves the default view while
the inspector and the live idle column stay open. Reconnect a worker with the same
identity to confirm it appears once. Review 1440, 1024, 390 and returned 1440 widths.

### Workers past-workers toggle (HS2-CPBSG9)

In a disposable checkout, register a live integrator and a worker with a short
lease that holds nothing, and let the worker's lease expire. Open Workers: the
status strip ends with **1 Past**, not pressed, and the expired worker has no
column. Press it: the worker returns as a normal column with a muted **Past**
badge and a **Last seen** time, and no Disconnected warning. Press it again: the
column leaves at once. Press it a third time, switch to another project and back,
and check the choice stayed with the first project. With VoiceOver, the toggle
reads "Show 1 Past Worker" with its pressed state. Review 1440, 900, 390 and
returned 1440 widths in light and dark.

### Worker preference starvation (HS2-JXQJKR)

In a disposable checkout with Workers enabled, set the shared
`coordination.starvation_delay_seconds` to a short positive delay. Register a live
assignment authority and an idle worker whose strict filter excludes two Up Next
ready tickets. Open Workers and run the authority's `coordination next`, then
`next --after <cursor>`. Before the threshold, the strict worker is idle and the
starvation banner is absent. At the threshold the waiting authority returns and the
Workers status region displays **Starving Tickets**, the source, both slugs and their
unmatched ages. Review 1440, 900, 390 and returned 1440 widths in light and dark.
Check the banner's text, bounds, warning contrast and the worker column below it.
Register the same worker with matching filters. The authority observes the change,
and the banner disappears on the already open view. Drop and reconnect the tickets
channel, restore the strict filter and repeat the wait. The new episode has a fresh
age and the same banner reappears. In an isolated notifier configuration, select
**Starving Ticket** in a rule and confirm one delivery per episode. Strict filters
stay in force and no repeated network request is needed to refresh the banner.

### Worker branch, worktree and Git status (HS2-F27PB6)

In a disposable checkout with the Workers area turned on, add a linked worktree on a
new branch with one commit and one untracked file, and a separate unrelated repository.
Run `coordination register` once from inside the worktree and once from the unrelated
repository. Open Workers: the first card reads `<branch> · <folder>` with a branch icon,
the second **Location unknown**. Tab to the first control and press Enter: the dialog
names the worker, shows the branch, the worktree path relative to the project, the
default branch with ahead 1, and the untracked file. Create another file and press
Refresh; it appears. Press Escape: focus returns to the control. Open the second card:
it explains the checkout could not be verified and lists nothing. Delete the worktree
folder and reopen the first card: **Worktree Missing**. Detach HEAD in a worktree and
re-register: **Detached at <sha>**. With VoiceOver, the control reads its label and
"Show Git status". Review 1440, 900, 390 (dialog full screen, folder ellipsized before
the branch) and returned 1440 widths in light and dark. Check from a paired remote
browser that the card and dialog show the same relative paths and no absolute path.

### Code repository remote freshness over a hosted remote (HS2-QFCZFM)

Automated coverage uses local bare remotes. With a disposable repository on a hosted Git
service, open the project on two machines whose checkouts track the same branch:

1. Push a commit from machine B, then press Refresh in machine A's Repository Status popover.
   Expect **Changed since last fetch**, with the ahead/behind counts unchanged and nothing
   fetched.
2. Run `git fetch` on A and Refresh. Expect **Matches last fetch**.
3. Disconnect the network or revoke credentials and Refresh. Expect **Unknown**, the last
   reached time, and a reason without credentials.
4. Confirm that no Git credential prompt appears and that an idle open project makes no
   further `ls-remote` calls.

## Public beta package acceptance (HS2-Y17V12)

Use the same immutable candidate and final installer/archive bytes for HS2-7MGYJQ,
HS2-5PEWKJ and HS2-Y17V12. Record the full SHA, version, target, final hashes,
OS/runtime versions and durable evidence references. See [release preparation](releasing.md).
Synthetic fixtures and development-host installs do not satisfy these witnesses.
The 2.0 beta distributes `macos-arm64`, `linux-x86_64` and `linux-arm64` only
(`release.json` `targets`). Its checksums are plain SHA-256, and the maintainer
notarizes the signed macOS candidate at release time (HS2-Y17V12 decision).

- On a clean account or disposable native machine, download the signed installer,
  verify publisher/signature and checksum, install, launch the actual app, create
  a synthetic project/store, and exercise CLI, server, MCP, provider discovery and
  migrator startup. Use isolated homes and synthetic data; never the user's host.
- Install the previous accepted beta, save synthetic project/settings state, then
  upgrade using the candidate. Confirm state, source links and guidance host
  version survive. Exercise uninstall/reinstall without deleting user data.
- On Apple Silicon, run `npm run release:notarize` on the signed output first
  ([steps](releasing.md#notarize-the-macos-candidate-maintainer)). Then verify
  Small Tale's Developer ID and team, the notarization ticket, stapling and
  Gatekeeper acceptance (`source=Notarized Developer ID`) after a fresh download.
  Retain the separate clean-account witness required by HS2-R3AC9G.
- Windows is not in the beta. When it rejoins the target set, verify Authenticode
  and the approved publisher on x86_64 and arm64, with native executable headers,
  NSIS upgrade ordering and WebView2 bootstrap/update behavior.
- On Linux x86_64 and arm64, record the supported distribution/glibc baseline,
  run the AppImage there, and check the download with `sha256sum -c SHA256SUMS`.
  A build on a newer runner does not establish an older baseline.
- Extract each headless archive onto its matching clean native host. Add only its
  `runtime/bin` to PATH, run every executable, start the server on an ephemeral
  loopback port, and exercise CLI/API/MCP plus migrator help/export with synthetic
  input. Confirm provider packages and Node resolve from the archive after moving it.
- Review the generated license inventory, missing-notice list and native-library
  obligations. Include required notices before marking `licenses` passed.
- Complete each configured target's verification object only from these
  observations. Assemble once, after all files are final. The complete Release workflow
  must pass before the draft becomes public; download the resulting assets and
  confirm their hashes match the accepted set.

## Automated Coverage Summary

HS2-XYNRBG: `remote-startup-discovery.spec.ts` restores five saved remote tabs
against an isolated paired host and inspects wide/medium/phone/back-to-wide in
light and dark schemes. `remote-discovery-integration.test.ts` covers fresh
discovery on a later open and revocation before connection. Physical-machine
Keychain prompt/readiness verification remains separate in HS2-286111.

**Paired Mac startup credential access (HS2-286111).** In two disposable paired
Mac accounts, restore a synthetic remote project and hold the startup Keychain
request on the requesting Mac, then repeat with the peer waiting after pairing.
Confirm the placeholder names the Mac that needs attention while the interface
stays responsive. Allow access on that Mac and confirm the wait clears and the
project opens. Deny in a separate attempt, verify the refusal and the retry
action, then allow on retry. While a request waits, switch to another project
and close the original tab. Confirm late status does not move selection or
return the closed tab. Inspect 1440, 1100, 390 and returned 1440 widths in both
color schemes. Use only disposable Keychain items and synthetic project data.

- The terminal drawer omits **Message AI Session** and never opens its browser-native prompt (HS2-JVSFES).
  The [terminal AI session messaging coverage](TEST-COVERAGE.md#terminal-ai-session-messaging-hs2-nn6exp)
  records the responsive browser case, separate drawer behavior checks, and supported CLI and authenticated API delivery.
- Terminal sizing policy transitions and disconnect healing are automated in Rust and
  server WebSocket tests; only the real multi-device presentation remains manual.
- mTLS certificate/ACL behavior is automated; only physical-device enrollment UX remains.
- ACP wire parsing has scripted unit and contract-fixture coverage; the provider-backed
  OpenCode smoke above guards executable/provider integration drift.
- Codex hook generation, allow/deny/fallback/retry mapping, timeout behavior, setup merge
  safety, and subdirectory launch are automated without credentials; the gated provider
  smoke above guards the installed Codex lifecycle contract.

### Unconfirmed claim ownership (HS2-92BV6R)

With synthetic tickets, merge a peer release that clears the projected holder while
a local lease remains live in history. Confirm the local worker receives a stop-work
notice without a claimed replacement holder; repeat sync before and after delivery
and restart to check no duplicate. Leave the session unreachable, then reconnect and
confirm delivery. Confirm history stays unchanged and ambiguous mutations remain
refused. In the real ticket inspector/reader, inspect the unconfirmed claim banner
at wide, medium and phone widths, return to wide, and check both color schemes.
