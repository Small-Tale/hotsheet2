# Affected local verification

HS2-RS0FFT promotes the HS2-FCCRCK dependency planner to the supported local
gate. `scripts/check.sh --plan` prints the baseline, changed paths, selected and
omitted stages, reasons, and bounded browser commands. `scripts/check.sh` executes
that plan. `scripts/check.sh --full` selects every local package stage. CI retains
the full browser shards, Rust coverage, and platform checks.

Client changes normally run web lint, typecheck, unit tests and build, shared
format/policy/contract/generated-artifact checks, real-server contract and shell
smoke flows, and affected browser files or provider test names. They omit unrelated
Rust, migrator, and spike suites. Source-derived cross-package edges remain in
`scripts/gate-plan.mjs`: public assets can affect Rust, and Rust/migrator changes
select their dependent packages. Unknown paths, missing baseline, configuration,
lockfiles, toolchain, gate scripts, or ambiguous stages select the full package gate.
High-risk changes retain full affected suites.

The root developer entry (`src/README.md`) selects the repository-wide checks and
any tooling tests registered as readers of that file (HS2-TSP3J8). Other paths
in the same change independently select their affected checks.

HS2-PDNJA0 makes a Rust server router edit or an OpenAPI source edit select the
real-server `contracts.spec.ts` browser check and its fixture as mandatory local
work. A router-only or OpenAPI-only edit does not pull in shell composition. This
closes the selection gap exposed by HS2-F1QJ03's missing note-doctor contract.

HS2-K1WG2E makes an edit to a server watcher source (`watcher.rs`,
`store_watch_scope.rs`, `target_store_watch.rs`, `code_ref_watch.rs`) select the HTTP
watcher invalidation contract (`cargo nextest run -p hotsheet-server --test http
--retries 0 -E 'test(/watcher|registered_store_gets_its_own_watcher/)'`) as a forced
stage ahead of the long Rust suite. A CI First run that spends its budget inside the
full Rust stage has therefore already proved the contract. Linux-only watcher cases
are not covered by this macOS stage (HS2-E13GV2).

HS2-E13GV2 covers those Linux-native watcher cases (`#[cfg(target_os = "linux")]`,
`hs2_c3req1_linux_*`). On a Linux host a watcher edit adds them as a forced,
retries-off stage. On macOS or Windows the plan, the gate log
(`Linux-only watcher tests deferred to CI: …`) and the receipt's `linuxWatcher`
field name them as deferred. The completion note must then cite the green Linux CI
Rust job rather than claim they ran locally. The maintainer chose this over an opt-in
Docker probe on 2026-11-25.

HS2-CWP7G0 selects `bash clients/macos-screensaver/check.sh --build-web` on
macOS when the native saver or a shared standby page input changes. It builds
the bundled page in a temporary directory, verifies the universal bundle, and
runs the real AppKit and WebKit hosting harness. The macOS ARM64 Platforms Core
job runs that same command after installing Node dependencies.

HS2-12K3FN lets a push whose updates all delete non-main branches skip the gate in
`.githooks/pre-push`, because such a push sends no commits or tree. Deleting
integrated `merge-pending/<SLUG>` branches with `coordination merge-pending-prune
--apply` is the main use. A push that also sends commits, and any update to `main`,
keeps the normal path.

HS2-JEC9P8 lets an unreserved push with no ref updates exit before the gate.
A push carrying a main-integration window token still requires exactly one ref
update.

HS2-0BP0G8 lets a push whose every update creates, advances or deletes a
`merge-pending/<SLUG>` parking branch skip the gate too, even though it sends commits.
Parking branches never ship: their commits reach `main` only through the
main-integration window and the covering `main` CI run, which keep every gate. Work
parked this way may therefore defer local checks, such as client suites, to the
integration ticket (maintainer decision, 2026-11-27). A push that also updates any
other branch, or `main`, keeps the normal path. Because `core.hooksPath` names the
main checkout's `.githooks`, the exemption applies from worktrees once that checkout
carries this hook.

HS2-WRNJXN adds `.githooks/reference-transaction`, which refuses to delete a local
branch whose commits exist nowhere else. On 2026-12-10, worker handoffs held only on local
worktree branches were deleted and their objects pruned before integration. Deleting a
branch also deletes its reflog, so nothing else kept the commits.

The hook allows deletion when a local or remote-tracking branch retains the tip
after the transaction. An exact or descendant tip written by the same transaction
also keeps the work reachable. Proof from the existing refs excludes scheduled
updates and deletions, including aliases to their prior values (HS2-J80X5W).
A surviving remote `main` can also establish patch equivalence for a cherry-picked
handoff. Patch equivalence requires
a successful Git comparison. After a read failure, the hook can still accept
proof from another tracking branch (HS2-MRQDJW). Each merge commit needs exact
reachability because distinct resolutions can share the same parents (HS2-5XM9BT).
The hook allows the source removal for a plain `git branch -m` rename and
`verified-worktree-cleanup` removals of merged branches. Force renames require
independent reachability for each tip that Git removes. Git can remove an
already-protected source name before rejecting an unsafe destination replacement
(HS2-39Y68J).

After `git pack-refs` writes a branch to the packed ref file, Git prunes the loose
copy. The hook accepts that prune when the Git operation is packing with pruning
enabled and the packed file already holds the same branch name and exact old tip
(HS2-FTH4JP). Ordinary branch deletion still needs independent reachability even
when a packed copy of the branch exists.

Otherwise it aborts the transaction and names the fix: push the branch as
`merge-pending/<SLUG>` first, which the workflow already requires of any handoff. For a
deliberate discard, set `HOTSHEET_ALLOW_UNSHIPPED_BRANCH_DELETE=1` for that one command.

The hook does not stop `git checkout -B`, `branch -f` or a reset from moving a branch off
its commits, but the branch's reflog still holds them afterwards. Like the other hooks, it
takes effect in every worktree once the main checkout carries it.

## Read-only dependency edge preview (HS2-55MWQ9)

`scripts/check.sh --plan` also reports an `edgePreview`. This is a candidate
selection for two exact private paths from HS2-D461XW: the Rust CLI broken-pipe
parser body and the web trailing-task timer module created by HS2-K5E2KF. The
Rust preview reads `cargo metadata --no-deps` and verifies that every declared
workspace member has one uniquely named package (HS2-A9KKS6). It walks reverse
regular dependencies and names direct parser/CLI tests plus compilation of every
reached crate. It checks that every byte outside the private parser body is
unchanged against the Git base. The web preview requires the public-import lint
boundary, public contract tests, and shipped provider composition case, then names the focused
Vitest and browser commands. These commands are candidates alongside the
existing global floor, lint, typecheck, build, and cross-package checks; the
preview does not execute or issue receipts for them.

A public signature, generated contract, router, shared input, mixed path set,
missing baseline, missing consumer, unresolved internal edge, or incomplete or
ambiguous metadata reports `mode: broad` and keeps the existing gate.
The `requiredGate` field says the preview never replaces a selected stage
(HS2-DAA8AB); `scripts/check.sh`, the push hook, and exact-input receipts
still use the same required stage selection. Synthetic mutation tests pin both
candidate paths and compare private, public-contract, and cross-package plans
against the complete checked-in stage catalog. The measured required
edit-to-green reduction is **0 seconds** at this stage because the preview does
not execute; no missed failure has been observed in those plan tests.
HS2-DAA8AB closed without promoting these candidates: CI First (HS2-ZGS7JP) made
covering main CI the gate, so no local selection change needs a matched
selected/full comparison first (see [Selection replay against CI escapes](#selection-replay-against-ci-escapes-2026-12-09)).
CI continues its full regression. No measured edit-to-green saving is attributed to
this preview.

## Browser engines in gate evidence (HS2-HW6VED)

Every selected and deferred Playwright stage in `--plan` output and in the receipt carries
its actual engines, files and grep under `browserCoverage`, together with the CI browser
matrix. A passing gate prints `Browser engines run locally: …` and, for deferred browser
stages, `Browser engines deferred to CI: …`. Passing receipts count completed
stages and reused exact results as local evidence and include runtime deferrals
with covering CI. The plan shows expected coverage before execution (HS2-NP5T0A).
The default engine is Chromium. WebKit appears
only for `--browser=webkit` commands and for specs that launch it themselves. A handoff
quotes these lines rather than describing focused WebKit coverage as a full engine matrix.
The matrix and its measurements are in
[12-code-organization-and-testing.md](12-code-organization-and-testing.md#browser-engine-matrix-hs2-hw6ved).

## Platform cfg code in gate evidence (HS2-A7X8F5)

The gate compiles Rust only for its host, and a local cross `cargo check` cannot build the C
dependencies' build scripts. `--plan` output and each receipt therefore carry `platformCfg`:
the changed Rust files whose changed lines lie in, or are, platform `cfg`-gated code. A passing
or reused gate prints `Platform cfg code deferred to CI: …`. A handoff quotes that line, and the
covering `main` CI run (Linux) or the Platforms workflow (Windows, macOS) is the evidence for
those branches. The scan and its measured 55-65 ms cost are described in
[12-code-organization-and-testing.md](12-code-organization-and-testing.md).

The Windows branches are no longer only deferred (HS2-V3R4JR). Whenever a change reaches the
`rust` group, the gate runs `node scripts/windows-cfg-check.mjs` after `cargo lint`: the same
clippy pass for `x86_64-pc-windows-gnu`, with stub C tools so the build scripts pass without a
Windows sysroot. It runs for every Rust change, not only for changed `cfg` lines, because code
that only a `cfg(unix)` branch uses can lose its last Windows caller in an ordinary edit. It
adds 34-36 s to a warm Rust gate and 70-90 s to a cold one, and it is part of the T0/T1
mandatory floor like `cargo lint`. The per-commit `windows-cfg` CI job
runs the same script, which covers smoke and standalone pushes. Linux branches on a macOS host
and macOS branches stay deferred to CI and Platforms. The stubs and measurements are in
[12-code-organization-and-testing.md](12-code-organization-and-testing.md).

## Reporting Platforms failures to Hot Sheet (HS2-C6P32J)

After the Platforms matrix settles, the final job reads the tested attempt and
uses the built `hotsheet-cli` to report failed targets in the Hot Sheet ticket
store. The failure identity combines the target, job kind, and failed step.
Browser test shards share a failure key. Keep job and step labels stable when
editing the workflow so open tickets continue to receive their run links.

A new failure creates a high-priority bug. Later runs update the open ticket,
and repeating the same run leaves its history alone. When the whole target
passes in a later run, its open failure tickets receive one recovery note for
the failure episode. A person can close them when the evidence is sufficient.
The ticket includes the run link, tested commit, target, step, and any
bounded JUnit test names available for that step. Logs stay in Actions.

For recurring native macOS browser boot aborts (HS2-V01C3H), the existing shard
command runs alongside a read-only SystemConfiguration notification observer.
Each shard uploads `platform-macos-network-events-<target>-<shard>` even if
its tests recover on retry. The bounded JSONL records UTC receipt time, observer
elapsed time, and counts of global, interface, service or other state notification
keys, with a fixed subtype allowlist (IPv4, IPv6, link, DNS, proxies, or other). It never reads or emits their values or names. Compiler or observer failure
is recorded independently, and the browser command's exit status is preserved.
The shared provider fixture records the first browser receipt of
`ERR_NETWORK_CHANGED` before navigation and prints UTC/counts on a failed boot,
plus earliest tracked request-start UTC when available. Request start is a lower
bound, and event receipt is clock correlation evidence rather than proof of the
causal interface event. Compare the sanitized notification artifact with the
failed Playwright attempt's timestamps and boot diagnostics.

The writer uses a disposable Git snapshot with no remote configured for the
CLI. Its separate transport checkout publishes one fast-forward after all
ticket edits are committed. If another writer advances the store branch, the
reporter retries from the new branch tip and checks the run markers again.

To enable writes, create a dedicated SSH key and register its public half as a
write-enabled deploy key on `Small-Tale/hotsheet2.hs2` only. Store the private half
as the `HOTSHEET_PLATFORM_TICKET_STORE_SSH_KEY` Actions secret in
`Small-Tale/hotsheet2`. Run these commands from a private directory.

```sh
ssh-keygen -t ed25519 -N '' -C 'Hot Sheet Platforms' -f platform-ticket-store
gh repo deploy-key add platform-ticket-store.pub --allow-write --repo Small-Tale/hotsheet2.hs2
gh secret set HOTSHEET_PLATFORM_TICKET_STORE_SSH_KEY --repo Small-Tale/hotsheet2 < platform-ticket-store
```

The headless `node scripts/platform-failure-report.mjs check` fails with the
setup steps when its credential environment variable is missing. The final
workflow job displays that setup result and skips ticket writes until the key
is configured. A release caller passes the same named secret and grants
`actions: read` and `contents: read`. The writer uses the tested revision
after verifying that it belongs to reviewed `main`.

## Saturated `fseventsd` on a macOS gate (HS2-9GGNQQ)

The macOS real-stream watcher tests in the nextest stage first time one raw FSEvents round trip
(30 s cap). On a host where `fseventsd` is saturated (HS2-HKT77F), they fail at once with
`fseventsd saturated: first delivery took N s (cap 30 s); real-stream watcher results on this host
are not product evidence`. That line appears in the nextest failure excerpt the gate summary
prints. It is a host condition, not a product regression. It is still a failed check, never a pass:
record it in the ticket and leave those tests to the covering `main` CI run, or rerun them once
the host recovers. The same prefix appears when `fseventsd` stalls during the server's
root-scope smoke test. In that case the round trip is timed again at the stalled stage, and the
message ends with that stage (HS2-QGGGTQ). Restarting `fseventsd` or rebooting is the remedy HS2-HKT77F recommends. The
probe, its cap and the choice to fail rather than skip are described in
[12-code-organization-and-testing.md](12-code-organization-and-testing.md).

## Workspace chrome selection (HS2-P9A21R, HS2-4S22C4)

A change to a workspace chrome owner selects the phone navigation and resize cases
in `mobile-layout.spec.ts`, the title remeasurement case in `search-scope.spec.ts`,
the warm-switch search width cases in `project-tab-warm-cache.spec.ts`, and the
mode-transition and search-focus cases in `providers.spec.ts`. The owners are
`app-shell`, `workspace-controls`, `workspace-header` and
`workspace-composition-surfaces` (`.tsx` or `.css`), `workspace-toolbar-visibility.ts`
and `features/hot-sheet-shell.tsx`. HS2-6PZ35D narrowed the phone workspace search
from `app-shell.tsx` and broke the last two after a green local gate.

## Browser specs that exercise a changed module (HS2-N7EY18, HS2-R1D0S5)

Browser selection used to pick specs from path keywords (`terminal`, `timeline`,
`command`, and similar). Two defects escaped that way:

- A `terminal-viewport-runtime.ts` change ran only `terminal-feedback.spec.ts`. It
  missed the specs that route the terminal attach socket.
- A `ticket-search-field.tsx` change ran no `providers.spec.ts` case that renders the
  field in its shipped parent.

`scripts/gate-browser-exercise.mjs` now reads the working tree and adds the specs
that reach each changed client module.

The index uses source rather than a hand-kept map, so a new spec or module needs no
gate edit. It uses these hooks:

- **The module's own hooks.** These are the class tokens prefixed by its file stem
  (the root-class convention) and the classes its sibling stylesheet defines. For the
  changed module, they also include the classes it queries or toggles, with their BEM
  block. They also include the route shapes it builds or matches: the template
  `/terminals/${id}/attach` and the regex `\/terminals\/([^/]+)\/attach` both become
  `terminals/*/attach`.
- **Its direct plain-`.ts` helpers' hooks.** The runtime's attach URL comes from
  `terminal-viewport.ts`. Child `.tsx` components keep their own surfaces.
- **Its nearest shipped parents' hooks**, when the module has none of its own.
  `app/`, `main.tsx`, and `ux-demo/` are never walked through, because they import
  nearly everything. A module reached only through them keeps the existing
  shared-infrastructure rules.
- **Its `data-component` names (HS2-MZJQYD).** Specs often locate a composed
  component as `[data-component="…"]` rather than by class. A module's surface
  includes the multi-word names it renders literally (`data-component="hs1-job-banner"`).
  It also includes the names that flow through a forwarding component. ShellBanner
  renders `data-component={component}`, and `hs1-migration.tsx` passes
  `component="hs1-cleanup-banner"`. That name belongs both to the forwarding child
  and to each shipped parent that passes it; demo and test importers do not count.
  The HS2-YCB15Z escape showed why: a ShellBanner change selected no
  `hs1-migration.spec.ts` test, though that spec asserts
  `[data-component=hs1-cleanup-banner] > [data-component=state-banner]`. Names are
  added only after the class-based surface and the parent walk above, so they
  widen a selection and never narrow one.
- **Other blocks' elements and its own `data-*` names (HS2-HPT7HX).** A module's
  surface also includes the BEM elements of another block that it writes
  (`ticket-search-help.tsx` renders `class="ticket-search-field__help"`). It also
  includes the multi-word `data-*` attribute names that no other shipped module
  renders (`data-syntax-group`). The 6348ea8ae escape showed why: the syntax help
  owned no class with its own stem, so the walk reached only `ticket-search-field`,
  and the `ux-demo.spec.ts` test that queries `.ticket-search-field__help` and
  `[data-syntax-group]` was neither run nor deferred. A `data-*` name that several
  modules render (`data-ticket-slug`, `data-note-id`) identifies a record rather
  than the module, so it does not count. One-word names (`data-key`, `data-state`)
  do not count either. Like `data-component` names, these are added after the walk.
  They widen a selection and never narrow one.

  The change was measured on 2026-12-09, changing each of the 904 shipped client
  modules alone. A selection unit is a selected spec file or grep title. Before the
  change, these selections summed to 21,857 units; after it, 22,074 (+1.0%). The
  median stayed at 2 units. 51 modules grew, by a median of 3 units, and none
  narrowed. The largest growth was `ticket-board-column.tsx` (22 to 48) and
  `workspace-controls.tsx` (2 to 26). BEM elements alone added 109 units. Counting
  every multi-word `data-*` name would have added 923 units (+4.2%);
  `command-schedule-dialog.tsx` would have gone from 0 to 119 through
  `data-ticket-slug`.

- **Unique literal accessible names (HS2-2E5PZX).** Multi-word JSX `aria-label`,
  `ariaLabel`, `label`, and `title` values between 12 and 100 characters count
  when exactly one shipped module declares the value. A name matches a literal
  `getByRole` name or `getByText` in a shipped spec, including local helpers.
  Ambiguous labels, dynamic expressions, ordinary prose, and names found only in
  imported fixtures do not extend selection. These hooks are added after the
  structural and parent checks.

Each spec is split into top-level test, `test.describe`, and helper blocks. A hook
selects specs as follows:

| Where the hook appears                                                           | What it selects                                |
| -------------------------------------------------------------------------------- | ---------------------------------------------- |
| A test body                                                                      | That test                                      |
| A helper                                                                         | Every test that calls the helper, transitively |
| Shared setup, an imported `tests/*.ts` fixture, or a direct import of the module | The whole file                                 |

`providers.spec.ts` and `ux-demo.spec.ts` are large, so each keeps its bounded title
`--grep`. Other specs selected through structural hooks run whole. A name-only
match in an identifiable test or local helper uses a title grep. A name in shared
setup uses the whole spec. A changed stylesheet stands in for its sibling component.

Demo modules under `src/ux-demo/` follow a separate rule. A third escape showed why:
HS2-EWF0FT added a note to the shared `READER_NOTES` fixture in
`content-components-demo.tsx`, and main CI then failed two `ux-demo.spec.ts` tests that
count those notes.

- **Entries reached.** A changed demo file reaches the catalog entries declared in its
  own `demoModule.entries`. It also reaches the entries of every demo file that imports
  it, transitively; `workspace-components-demo.tsx` renders `READER_NOTES` in
  `ticket-inspector`.
- **Matching.** Those entry ids match only in specs that open `/ux-demo`, either as
  `component=<id>` or, for a multi-word id, as a quoted literal. The selected
  `ux-demo.spec.ts` tests run by title.
- **No class hooks.** Demo code is not shipped, so a demo module's class hooks never
  select shipped specs.
- **Aggregators.** `registry.ts`, `catalog.ts` and `main.tsx` compose every entry, so
  a change to one of them selects the whole demo spec.

This keeps a fixture change to the demos that render it rather than the whole spec.
For example, `content-components-demo.tsx` reaches 46 entries.

Measured selections, in spec files (counting `ux-demo.spec.ts` once when its titles
are selected) plus `providers.spec.ts` grep titles. The counts include the contract and
shell-composition floor. The suite has 87 spec files, about 494 provider test
declarations, and about 194 demo test declarations.

| Changed module                             | Before            | After                            |
| ------------------------------------------ | ----------------- | -------------------------------- |
| `terminal-viewport-runtime.ts`             | 3 files, 0 titles | 26 files, 39 titles              |
| `terminal-replay-stream.ts`                | 3, 0              | 14, 15                           |
| `terminal-ws-bridge.ts`                    | 3, 0              | 23, 25                           |
| `components/ticket-search-field.tsx`       | 2, 0              | 5, 11                            |
| `inline-search.ts` (hook-less helper)      | 2, 0              | 8, 11                            |
| `ticket-timeline-data.ts`                  | 3, 0              | 4, 7                             |
| `components/note-card.tsx`                 | 2, 0              | 8, 11                            |
| `components/app-shell.tsx`                 | 4, 1              | 18, 41                           |
| `state.ts`, `trailing-task.ts` (root-only) | unchanged         | unchanged                        |
| `ux-demo/content-components-demo.tsx`      | 2, 0              | 14 files plus 115 demo titles, 0 |
| `ux-demo/list-demo.tsx`                    | 2, 0              | 2 files plus 1 demo title, 0     |
| `ux-demo/registry.ts`                      | 2, 0              | 3 (whole `ux-demo.spec.ts`), 0   |

**Catalog specimen counts (HS2-B42XMS).** The `ux-demo` inventory test (titled after
`CatalogExample`, HS2-Z3FMEZ) pins each catalog entry's specimen count. A changed demo file selects
the tests that open its entries. An entry id with a hyphen also matches the inventory's
`['entry-id', count]` literal, but a single-word id (`list`, `toolbar`) does not. When a changed
`ux-demo` file renders a different number of `<CatalogExample` specimens than its base (added,
removed, new or deleted file), the plan therefore adds the inventory title to the `ux-demo` grep.
Under CI First, that inventory runs with retries off after the shared fixture build and before
the wide providers and other browser suites (HS2-SB0EFN). A separately selected full browser
group keeps its coverage. Edits that keep the count, aggregators and test files add no inventory
requirement. Measured on 2026-11-07, the planning check took about 20 ms and the inventory test
ran in 9.2 s in Chromium, including Vite startup.

**Whole provider file scheduling (HS2-VNVBZF).** The local gate's unfiltered
`tests/providers.spec.ts` invocation can schedule independent cases across two
Chromium workers when the existing local policy allows two. The gate's report
flags leave that selection intact. A one-worker run, mixed file selection, CI,
explicit command-line options beyond gate reporting, and a higher environment
worker override retain the prior mode.

On December 13, 2026, two sequential runs on the same macOS host used the same
source, fixture binaries, two-worker ceiling, tracing and zero retries. The
serial file took 38m35s and the parallel file took 20m56s (45.8% less wall time).
Both yielded the same 660 passes and five skips by case ID. The median case
increased from 2.99s to 3.21s, and aggregate peak runner-process RSS rose from
3.92 to 5.96 GiB. WindowServer identity stayed the same with no surface alerts.
This sample measures the provider stage and does not establish a change in
ticket throughput or failure correction rates across the integration queue.

**Startup lifecycle bindings (HS2-5XX64Y).** Startup and activation code lives in the composition
root `app/runtime.tsx` and in controller modules with no class or route hooks, such as
`features/project-lifecycle.ts` and `remote-tab-reveal.ts`. Neither the hook match nor the walk to
shipped parents reaches the browser cases that drive it. HS2-A3J61P changed
`revealRemoteTabWhenIdle`, its gate never selected the HS2-CN0CS7 provider case, and the next
ticket's gate found the break. `LIFECYCLE_BINDINGS` in `scripts/gate-browser-exercise.mjs` binds
those paths to the ticket markers in the titles of the cases that drive them. The titles are found
in the spec, so renaming a test needs no edit. The cases join the same ranked, budgeted provider
selection. A marker that no longer resolves selects the whole spec, and a policy test in
`scripts/local-gate.test.mjs` requires every bound path to exist and every marker to resolve.

**Catalog-walking tests (HS2-1DF5PQ).** Some browser tests render every catalog entry without
naming one. The phone audit `touch-field-font.spec.ts` › `every UX demo keeps its editable text
fields at 16px or larger` walks the catalog through `flattenCatalog` from `/src/ux-demo/catalog.ts`.
Because no entry id appears, a new or changed demo never matched it, which is how CI run
41296063177 found 12 px Announcer demo fields on phones after the local gate passed. Any changed
`ux-demo` source (not tests) now selects each catalog-walking test by its own title: the nearest
enclosing `test('…')`, through a per-file `--grep` stage. A walk outside any test (in a helper)
selects the whole file. Measured on 2026-11-07, the audit test alone took 17.0 s in Chromium,
against 53.4 s for its whole file. Shared layout compositions such as `project-tab-bar.tsx`
already select their geometry cases through the exercise index; the project-strip overflow case
is selected for a `project-tab-bar.tsx` change.

**Shared demo-state smoke (HS2-79GJYG).** An `app-shell-demo.tsx` or its shared
`components/demo-state.ts` edit first runs a focused UX demo browser stage for
specimen counts, application states, interactive project tabs, and their reorder
behavior. This stage runs before the broader affected browser command, so CI First
can reach those state contracts within its budget even when the full suite is
deferred. Covering CI still runs the broad browser suite.

**Compact terminal search and atomic startup (HS2-4CX8DH).** Terminal drawer
and search changes select the compact drawer catalog case. App startup,
composition, and responsive app-root dialog changes select the remembered-project
startup case. These two Chromium checks use exact titles or ticket IDs and run
with retries disabled immediately after their shared fixture, ahead of broad
suites in the affected plan. Other cases retain the normal CI First budget.

**Project Sidebar alignment on Kerf upgrades (HS2-QGP012).** A change to a direct
locked Kerf package's version, source, or integrity selects the shipped Project
Sidebar alignment case and its ProjectSidebar composition demo. The two exact
Chromium cases run with retries disabled after one fixture build, ahead of the
wide suites. Other dependency changes retain the standard lockfile fallback.

## Scoped repository-wide checks (HS2-3ZJBRM)

The local stage catalog now runs repository-wide Prettier and `cargo fmt`
separately, then selects web source lint only when `clients/web/` inputs or the
catalog-linked `docs/ux-components.md` change. Web source lint still includes
warning-free ESLint, generated component catalog byte checks, and UI doctor.
The ordinary `clients/web` `npm run lint` command retains all four checks for
developers and CI. Thus a Rust, migrator, spike, or unrelated docs edit does not
pay for web source lint, while web source and generated-artifact edits do.

Root Node tests are two declared stage lists. The cross-package policy list
(instruction, pinned guidance, feature coverage, quarantine, gitgist and Rulesync)
stays mandatory. The script-local tooling list is selected when the full fallback
applies, and when a repository file it reads as a fixture changes. Its tests read
`scripts/`, configuration inputs already classified as full-fallback paths, and the
files `scripts/root-test-fixtures.json` records (HS2-WC74CR); a new or changed test
list is unclassified until reviewed.
The fixture list comes from reads recorded by `scripts/root-test-reads-preload.mjs`.
It records tracked files outside `scripts/`, plus the exact CI failure attribution
inputs reviewed under HS2-21E0KN, when a test file or its Node child reads or imports
them. At exit a test file fails, naming the files, when it read one the manifest
does not declare for it. `node scripts/root-test-fixtures.mjs --write` reruns the tooling tests in
record mode and rewrites the file entries. For a read-only comparison, run
`node scripts/root-test-fixtures.mjs --check` (HS2-E61ZDD, HS2-PWAP53). After the
full tooling suite succeeds and every reader reports, it fails for declared
file-reader pairs unobserved on that host or observed pairs missing a file or
directory declaration. The manifest stays intact. Review platform-specific reads
before removing an entry.
`local-gate` and `browser-engines` index the
real web client, so the manifest also has reviewed `directories` entries
(`clients/web/src/` and `clients/web/tests/`): a file added there is covered without
regeneration, and the generator omits the files they cover. When only fixture reads
select the tooling group, the stage runs just the test files that read a changed
file, so a web source or spec change now runs those two files (66 s on the shared
Mac, 2026-11-21) instead of none. HS2-3RTF0G is the miss this closes:
`gate-edge-plan.test.mjs` reads `crates/hotsheet-cli/src/broken_pipe.rs`, and a change
to it selected the Rust, web and migrator groups but not the tooling tests. The
recorder sees reads through Node's `fs` module and module loader only; a file read by
Git or another non-Node child is not recorded.
CI's root test steps hand-list the same files, and `scripts/gate-plan.test.mjs`
fails when a file in either list is missing from `.github/workflows/ci.yml` or CI
runs a root test that neither list classifies (HS2-E6NFF6).
Root scripts outside the reviewed attribution inputs, hooks, CI, package manifests
and locks, toolchains, formatter code, shared guidance generators, and unknown
paths still select every stage. The
planner tests mutate positive and negative paths, and exact-input receipt tests
check that a docs edit invalidates global formatting but not web-only lint.
Full CI keeps its existing package and browser coverage.

On the shared Mac, HS2-D461XW's 20-sample p75 for the former mandatory
repository-wide stages was 256.501 s: `cargo fmt` 2.958 s, combined root tests
74.667 s, coverage/quarantine/role checks 3.691 s, and web lint 175.185 s.
Direct runs of the new cross-package policy command and Prettier command took
5.084 s (32 tests) and 24.640 s respectively. Combining those observations with
the unchanged p75 stages gives a **36.373 s modeled sequential floor**, a
**220.128 s (85.8%) reduction** for a narrow non-web change. This is a stage-cost
comparison from different runs on one shared host, not a matched end-to-end
edit-to-green result; affected Rust, typecheck, unit, browser, and other package
stages still add their own time. No matched selected/full timing pair exists;
HS2-DAA8AB closed it as superseded by CI First.

## Per-ticket time budget (HS2-GN06JT)

The checked-in `scripts/gate-budget.json` sets a five-minute planning target. With
`scripts/check.sh --tier T0` or `--tier T1`, the planner always keeps formatting,
lint, typechecks, repository policy and generated-artifact checks, plus suites that
directly test changed source. It ranks the remaining affected suites by relevance
and admits only stages with a known local timing estimate that fit the remaining
budget. An unknown or CI-only estimate is deferred to covering CI. The plan lists
each selected and deferred stage, its estimate and the reason. If the mandatory
floor exceeds five minutes, every floor check still runs and the overrun is shown;
there is no deadline or mid-stage interruption. `--budget 15m` overrides the
checked-in target for that invocation. `--full` still runs the full local gate.

`--tier T2 --t2-stage '<cwd>::<exact command>'` accepts an explicit analyzed stage
selection without a time cap. Mandatory floor checks remain selected. The command
requires an explicit selection when other affected checks exist. The receipt
records that selection, so `scripts/push.sh` and the pre-push hook, which verify a bare
`scripts/check.sh` receipt, reuse a passing T2 receipt for the same tree when re-planning
with its recorded selection reproduces the exact receipt key. A bare run with no such
receipt is refused and names `--t2-stage` (HS2-BNAYKG). The risk analysis
and chosen checks belong in the ticket's preliminary thoughts. HS2-VQ5ND5 resolves
tags through normalized provider tickets. `--ticket <slug>` or
`--ticket <connection_id>:<native_id>` takes precedence, followed by one slug in
the clean HEAD commit subject, then the one live claim held by
`HOTSHEET_WORKER_ID`. Ambiguous or missing resolution is printed in `--plan` and
uses the default T1 budget. An untagged ticket also uses T1. A ticket with
`tier:T2` is uncapped and needs the analyzed stage selection when affected
non-floor stages exist; conflicting tier tags fail the plan. `--tier` remains a
headless override for an explicit analyzed or diagnostic run. HS2-EJ8JTG owns
the corresponding worker and policy wording.

The slug and claim lookups query only the local Git stores this checkout links
(`.hotsheet2/store`, a directory or a locator file), falling back to other local
Git connections but never to a GitHub, GitLab, or Jira connection, even though
provider configuration is machine-wide. They never list a whole store: a slug
resolves through one `provider-get <connection> <slug>` per linked connection,
and a worker's claim through `ls --claimed` plus `provider-get` for each claimed
row. A full listing of a store with about 7.5k tickets exceeded the gate's
subprocess buffer (HS2-QP65TN). Only a "not found" answer counts as an absent
ticket. Any other lookup failure (an overflowed buffer, a timeout, a locked or
unreadable store) stops the plan with the connection and error named. If another
linked connection still found the ticket, the failure is printed as a warning
instead. A failed lookup never silently becomes the default T1 profile. Every `hotsheet-cli` call the gate and
`scripts/push.sh` make for this runs with `HOTSHEET_NATIVE_SECRETS=deny` and a
30-second timeout, so finding a ticket never reads the OS keychain or waits on a
network provider (HS2-EBZ0CS). A configured development strategy is resolved by
the newest of the installed and `target/debug` CLIs that can resolve it; when
none can, the error says to rebuild `hotsheet-cli` and names the strategy, and a
push that then lacks a receipt repeats that reason (HS2-Y183ZJ).

### Best-effort gate under CI First (HS2-ZGS7JP)

When the effective development strategy is CI First (`docs/34-development-strategies.md`),
the gate is best effort for every tier, T2 included. It plans the floor and affected
checks within the strategy's budget (10 minutes unless the policy sets
`best_effort_budget_minutes`; a shorter `test-budget:` tag lowers it and `--budget` overrides it for one run),
without an analyzed T2 selection or a reviewed test plan. Unlike the T0/T1 planning
target, this budget is also enforced while the gate runs: once it has elapsed, no further
stage starts, and each unstarted stage is deferred to CI rather than failed. The output
lists every deferred check, and the receipt's `bestEffort` block records what ran, what
the plan deferred and what the clock deferred. Feature coverage matrix validation
runs before broad affected suites (HS2-PQVRR1), so an unrelated suite failure cannot
hide malformed coverage evidence from the local check. A failing stage still fails
the gate. The cheap server route/OpenAPI completeness check runs next, before broad Rust
suites (HS2-140YMZ); it catches a newly added undocumented path or method even when a later
browser contracts test would be deferred. Its selected or deferred status appears in the
same plan and receipt as every other stage.

**Static checks run first and are never clock-deferred (HS2-C8PWWV).** Formatters, linters,
typechecks and the cheap cross-package `always` floor (`cargo fmt`, `cargo lint`, the
Windows cfg clippy pass, `format:sources:check`, web `lint:web` and `typecheck`, migrator
and spike `lint`/`typecheck`) run before every suite in every gate mode, keeping their
relative `check-full.sh` order, and the CI First clock never defers them. Before this, web
ESLint ran after `cargo nextest`: a stacked full gate stopped on two nextest load flakes
before `lint:web` started, and an unused import in a web spec reached main.
`staticCheckStage` in `scripts/gate-budget.mjs` is the one predicate for both rules. The browser
shard policy also runs in this floor and checks the ten-minute Node watchdog in
the workflow and local gate commands (HS2-WGY9E1).

**Changed root tests check their reads before any suite (HS2-H03GBF).** A changed
`scripts/*.test.mjs` from the tooling list, and every tooling test that
`scripts/root-test-fixtures.json` declares for a changed file, also run in their own
stage: `node --test --import ./scripts/root-test-reads-preload.mjs <those files>`. The
stage belongs to the `always` floor, so it runs with the static checks and the CI First
clock never defers it. A general root script change selects the full gate, and the whole tooling
stage runs after every suite, so on 2026-12-10 CI First deferred it twice
(HS2-947AVT, HS2-QXX81G). Both times a changed `platform-matrix.test.mjs` read an
undeclared repository file, and main CI went red. The floor runs only the tests the change
reaches. When fixture reads alone select the tooling group, it replaces the narrowed
tooling stage rather than repeating it.

**CI failure attribution inputs have explicit readers (HS2-21E0KN).** The two
attribution source modules, their two Node tests and the three checked-in synthetic
logs use the same seven-path inventory in the planner and read recorder. The
observed readers run in the mandatory floor, including the Platforms failure report
when the common parser changes. A deleted or moved input, a nonregular replacement,
no reader declaration, an unknown reader, an unlisted script, or a shared manifest
change still forces the full gate. General documentation and cross-package inputs
retain their usual selection. CI First keeps its configured budget and the full
covering main workflow.

**Web policy tests run before any suite (HS2-FR24AC).** The web counterpart: a changed
Playwright spec under `clients/web/tests/` runs `src/playwright-config.test.ts` and the
`eslint-policy` project, which grep every spec. A changed web file also runs each web
`src/**/*.test.ts` that reads it, meaning the test names the file in a string literal by
its path or file name with extension (`webTestReads`). A changed test that reads files
runs itself. They run as one `npx vitest run --project … <files>` stage in the `always`
floor, so the CI First clock never defers them with `npm run test:unit`. Binary suites
are never selected, so the stage builds nothing. On 2026-12-10 the budget deferred
`test:unit` three times, and an uncommented sub-budget action cap (HS2-4DCFMG), a host
modifier in a WebKit spec (HS2-5YZBPA), and a moved pinned literal reached main.

**Source inventories run in the same floor (HS2-VDYCMQ).** A non-test TSX change in
`clients/web/src/` selects the documented JSX collection inventory even when the policy
test never names the file. Any production web source change (`.ts`, `.tsx` or `.css` under
`clients/web/src/`, not a test) also selects every non-binary web test that walks a source
tree with `readdirSync`, other than the spec walkers that read `tests/` (HS2-768QX4). A
new Checkbox action in a component reached no name-matched test, so the instant-apply
policy first failed in main CI 49989980140. The selected scanners took about 7 seconds
together on macOS arm64 (17 files, 330 tests). A Rust source change under `crates/` selects the cross-crate
path spelling policy. A production Rust change under `crates/hotsheet-ticketing/src/` also
selects the error-preserving Git execution inventory, subject to that test's excluded
files. The scrubbed process-launch assertion also runs when Rust under the AI tools, CLI,
server, or terminals `src/` trees changes, including the checked fake-agent fixture, or
when its own policy file changes (HS2-1KB0SX). The stable workspace-binary assertion
also runs for changed Rust under any `crates/` subdirectory except `target` descendants.
This includes Rust integration tests and shared fixture code (HS2-RVDN7V). Changed paths
include deleted files and both sides of moves. The Rust floor compiles the existing standard-library-only policy
tests with the pinned compiler into a temporary directory and runs only the named
assertions. This keeps the floor cheap on a cold Cargo cache. The full web unit and
Nextest suites retain their usual budget and CI coverage.

**Whole-workspace Rust scans (HS2-ZC8BNC).** Any changed Rust source under `crates/`,
outside `target` descendants, also selects `node scripts/rust-source-policy.mjs
--workspace-scans`. That command compiles each standard-library-only test that scans every
crate's sources, as listed in `scripts/rust-workspace-policies.mjs`, and runs each whole
target. These scanners live in one crate but police all of them. A plain-string token
field added in `hotsheet-extsync` therefore never ran the secret-field scan in
`hotsheet-sync`, and first failed in main CI 50562284521. On macOS arm64 the eleven
targets build and run in about 12 seconds. Before it runs anything, the command refuses
to start if a test that walks the `crates/` tree is neither listed nor named as
Cargo-only, with the crate it links. A new scanner is therefore always selected or fails
the gate.

A rerun on the same inputs reuses passed stage receipts and spends a fresh budget on the
deferred stages. Under CI First `scripts/push.sh` does not require the receipt at all;
the covering main CI run is the gate.

**Browser cases within the budget (HS2-FXY4M2).** Under CI First an unforced
Playwright stage is not an uncapped floor. Before this change, a CSS edit in a component
selected seven whole spec files, 11 provider cases and 5 ux-demo cases as a mandatory
floor with an unknown cost. A changed `providers.spec.ts` once selected 621 cases. The
planner splits each browser stage into units: one whole spec file, or one `--grep`
alternative. Each unit gets a relevance rank:

1. A changed spec's own tests. The planner matches edited lines to complete test statements
   in the old and new source, so changes after a nested callback and renamed cases select
   their runnable titles (HS2-3R7DK6). Shared fixture edits, deleted cases without a
   corresponding rename, and changes that cannot be attributed select the whole file.
   When source changes independently select the whole provider spec, changed cases still
   run in the floor and the whole spec keeps its exercised-module rank. Exact indexed and
   named Providers witnesses run separately before an optional whole-file stage (HS2-2MAA9Q).
2. Named regressions: HS2-79GJYG demo-state checks, HS2-P9A21R and HS2-4S22C4 workspace
   chrome cases, the HS2-WWZS75 startup spec, and contracts after a router or OpenAPI change.
3. Specs and titles that exercise a changed module (HS2-N7EY18, HS2-R1D0S5, HS2-1DF5PQ).
4. The baseline real-server contracts and shell composition.
5. Path-name heuristics, such as terminal, timeline, command or attachment patterns.

A unit's cost comes from the timing history (HS2-TCCKRZ, below). A whole file uses
only qualified timings from passing local, unfiltered default Chromium invocations with
whole-file scope (HS2-2MAA9Q). The browser inventory determines the base engine for each
spec, including literal file-level overrides. Nested and computed browser options leave
the base engine unknown. A non-Chromium or unknown engine leaves the ordinary
timing available. Focused, sharded, repeated and retried reports, legacy file records and
generic CI imports leave whole-file cost unknown. A grep alternative uses
the p75 of that file's recorded passing cases, or else the existing file estimate divided
by the spec's statically declared `test(` calls.
That share overestimates a case in a spec that generates cases in loops. Each new
Playwright command adds 5 seconds, and the first selected unit adds the fixture build.

The maintainer chose to keep the cases for the changed module. Items 1 and 3 always run,
even when the floor alone exceeds the budget. They count toward the floor and run first:

- Changed-spec units (item 1) always run.
- Exercised-module units (item 3) are kept cheapest first. Their cap is the larger of the
  budget left after the floor and the changed-spec cost, plus `KEPT_EXTRA_MS` in
  `scripts/gate-browser-budget.mjs` (3 minutes). This safety valve bounds an unusually
  large exercised set. The rest of that set is deferred by name as
  `deferred to CI by the kept-case cap`.

The remaining items 2, 4 and 5 fill only what the budget leaves after the floor and the kept cases. They
are taken first fit in (rank, spec file, declared order) order, so the result does not
depend on stage order. A unit with no recorded timing is deferred as unknown cost, even in
item 3. An unknown floor estimate counts as zero here, and the run-time cut still bounds
the gate.

A stage whose units all share one decision keeps its command. A mixed stage becomes one
runnable command per decision: changed spec, kept, selected, deferred and trimmed.
After early named witnesses, budgeted browser stages run changed spec first, then kept, then by rank, so the run-time cut
reaches them last. The plan's `browserBudget` and the receipt's `bestEffort.browser`
record the counts. They also list each kept case planned past the budget
(`keptOverBudgetCases`, `keptOverBudgetMs`) and every deferred file or grep alternative.
The final log line `Browser cases (HS2-FXY4M2): ...` shows the same. The deferred
commands also appear in the plan and receipt deferrals. A forced browser stage
(HS2-RRNZYN high-impact paths, `testing:browser`) and an explicitly proposed browser
stage still run whole. Outside CI First, browser stages keep the HS2-GN06JT floor rules.

### Verified ticket worktree cleanup (HS2-HR3ZX4)

After a direct ticket or reviewed code handoff is completed, its claim is released,
and a green `main` CI run covers the shipping commit, invoke
`node scripts/verified-worktree-cleanup.mjs --project <main-checkout> --store
<store> --ticket <slug> --worktree <path> --shipping <full-main-sha>`. Add
`--operation <assignment-id>` for an integrator-reviewed handoff. The handoff
requires its durable integration record and reviewed worktree/branch proposal.
For a reviewed findings handoff later retired with its recovery note preserved,
cleanup also requires the exact findings, review-return, and retirement notes plus
one later same-worker code handoff that is done and shipped through the usual green
batch and CI proof (HS2-X4MM1P). Active, ambiguous, or unmatched handoffs refuse.
The command rechecks ownership, no live claim or work, an unlocked clean worktree,
source preservation, remote `main` ancestry, the exact-tree local gate receipt,
and covering green `main` CI immediately before removal. A direct ticket shipped
under CI First has no exact-tree receipt, and a restack gives it a new commit and
tree; cleanup then uses the CI First shipped-patch proof in
`docs/34-development-strategies.md` instead of the receipt (HS2-9KY275). A reviewed
nonbatch handoff integrated under CI First uses the same proof in place of the
integrator receipt, keeping its record, proposal and archive proofs (HS2-77QE0T). A dispatcher code
handoff integrated serially under CI First has no proposal and no batch member; its coordinator
handoff commit and durable integration record then map the source commit (HS2-KVDCP3). It uses ordinary
`git worktree remove`, then compare-and-deletes only the verified branch tip
(HS2-EBART6). A direct branch must be an ancestor of the live `origin/main` SHA
from `git ls-remote`, never the primary checkout's possibly lagging local `main`
or a stale tracking ref; a reviewed handoff may instead be preserved by its
archive ref. A missing, unfetched, or diverged `origin/main` refuses before any
mutation. Cleanup also refuses if a standard Node or Rust build directory in
another registered worktree resolves through the retiring worktree, including
intermediate links on the way to a dependency stored elsewhere (HS2-JBDXTP).
Ignored `target/` output leaves with an eligible worktree. The JSON result
reports each mutation in `mutations` (`worktree`: `removed` or `already_removed`;
`branch`: `removed`, `preserved`, `absent`, or `verified` on a dry run). If the
worktree was removed but the branch was preserved, `state` is `partial`, a
`branchReason` names why, and the command exits 2. A durable intent in the Git
common directory lets the same command, rerun, finish only the remaining verified
branch deletion without claiming the worktree removal again. It reports
reclaimed filesystem bytes; a refusal keeps the checkout intact and names the missing proof. Historical
dirty worktrees and stashes need the separate HS2-J37WRT review.

`deep-testing` runs every affected local stage without a cap. `testing:browser`
selects the complete affected Playwright files rather than bounded test-name
greps. `testing:perf` forces the directly affected web, Rust ticketing, or
migrator performance command into the local gate (HS2-A4HD9X).
`testing:platform` flags the ticket for Windows/Linux covering-CI
confirmation in the completion workflow. `test-budget:15m` replaces the default
T0/T1 target. Tags combine; `--plan` shows each selected stage's reason and the
resolved ticket/profile. Unknown `testing:*` tags, conflicting tier tags and
invalid budget tags fail explicitly.

The Rust command, `node scripts/perf-ticketing.mjs`, builds the local CLI and
measures 20 Up Next listings and claim/release pairs against 100 synthetic tickets.
It caps their p95 at 1,000 ms and 2,000 ms respectively. The migrator's
`npm run test:performance` exports 500 synthetic PGLite tickets after two warmups
and caps the five-sample p95 at 500 ms. Both commands print counts, observations,
and limits, use no provider credentials or customer content, and exclude fixture
setup/build time from the measured operation. These are broad regression bounds,
not throughput estimates. A tagged docs-only or unsupported path fails the plan
with an explicit missing-baseline message. The selected commands and profile are
part of exact-input receipts; unknown timing estimates remain visible in `--plan`
and cannot silently defer a forced performance stage. The opt-in checks add roughly
one minute of local setup for Rust on the measured busy host and a few seconds for
the migrator; CI still runs its full functional suites and does not treat these
local performance bounds as a replacement for covering CI.

The exact-input receipt records the ticket profile, budget, tier, selected and deferred commands.

The gate can use the caller’s `HOTSHEET_STORE` while resolving a ticket profile. It clears the
locator before launching each stage and again after interactive shell startup. Stage fixtures
select their own stores, including when a failed case is rerun (HS2-DKES52).

Gate stages never inherit the explicit browser fixture binaries `HOTSHEET_TEST_CLI_BIN` and
`HOTSHEET_TEST_SERVER_BIN` that `clients/web/tests/real-ticket-server.ts` prefers over the
Cargo target. Their capability probes cannot tell another worktree's build from this
checkout's, so an exact-tree receipt could otherwise record browser evidence from foreign
artifacts. The gate clears both before each stage and again after interactive shell startup,
and logs that it ignored them; browser stages use the checkout's own `npm run test:fixtures`
build. Standalone Playwright runs outside the gate keep honoring both overrides (HS2-QQYP1J).

A stage's whole process cohort ends with the gate process, however the gate ends (HS2-YHNT45,
HS2-CTMGXP). The gate runs each stage's `zsh -ic` shell through `scripts/stage-lifetime.mjs`,
which hands the gate's ordinary descriptors 0-2 to the stage unchanged, so interactive startup,
the stage's own foreground process group and terminal Ctrl-C behave as before. Descriptor 3 of
that owner is a lifetime pipe whose other end only the gate holds; the kernel closes it on SIGTERM,
SIGKILL or a crash, which a handler inside the blocked gate could never observe. The owner then
stops the cohort by ancestry only: it freezes its descendants top-down, adds members of process
groups a descendant leads (including reparented orphans), sends TERM, and after a three-second
grace KILLs what is left. It never signals its own process group (shared with the gate and its
caller) and never looks processes up by name or port. The stage itself gets `/dev/null` as
descriptor 3, so a background process it leaves behind cannot hold the gate's `spawnSync` open.
The owner mirrors the stage's exit status or terminating signal, so stage outcomes, interrupted
attempt records and receipts are unchanged; an interrupted gate keeps no stage or gate receipt.
Windows keeps the direct launch; native Job Object ownership is a separate follow-up.

For Cargo-consuming stages, including smoke and real fixture builds, the local
gate binds the resolved target and intermediate build directories to the
canonical Git worktree (HS2-XTEMXF). Cargo configuration and environment
overrides are resolved using the pinned toolchain. The Windows cross-check keeps
its stub-backed output separate. Execution pins the resolved paths and checks
ownership before a whole receipt, stage result, or partial retry can be reused.
The affected stage keys include the checkout and path evidence, while unrelated
stage keys retain their existing inputs. `--plan` reports the paths and ownership
state without claiming or creating directories. An empty custom directory can be
claimed once and reused by the same worktree. A populated unmarked custom
directory requires a fresh path. This policy does not change hosted CI commands.

When redirecting Mac gate scratch, start with a private directory on a
sandbox-writable path such as `mktemp -d /private/tmp/hs2-gate.XXXXXX`.
If the sandbox permits writing to an external volume, create the scratch
directory outside the repository and every linked checkout. A short symlink
from a private directory in `/private/tmp` can keep fixture socket paths short.
The standalone formatter fixture runs Cargo from its scratch package. Cargo
discovers the workspace from the package's physical directory, so an alias into
a checkout still puts the package under the checkout's `Cargo.toml`, where
Cargo rejects it (HS2-49V675).

In a dedicated gate launcher, set `HS2_SCRATCH_DIR` to the absolute path of the
private directory or its short alias. Before invoking `scripts/check.sh`, check
its physical ancestry and pass the same chosen path to each temporary directory
variable:

```sh
case "${HS2_SCRATCH_DIR:-}" in
  /*) ;;
  *) printf '%s\n' 'Set HS2_SCRATCH_DIR to an absolute private directory.' >&2; exit 1 ;;
esac
hs2_scratch=$(cd -P -- "$HS2_SCRATCH_DIR" && pwd -P) || exit 1
hs2_ancestor=$hs2_scratch
while :; do
  if [ -f "$hs2_ancestor/Cargo.toml" ]; then
    printf 'Choose scratch outside this Cargo tree: %s\n' "$hs2_ancestor" >&2
    exit 1
  fi
  [ "$hs2_ancestor" = / ] && break
  hs2_ancestor=$(dirname "$hs2_ancestor")
done
export TMPDIR="$HS2_SCRATCH_DIR" TMP="$HS2_SCRATCH_DIR" TEMP="$HS2_SCRATCH_DIR"
```

With ordinary system scratch, leave the temporary directory settings alone.

Before forming a plan or launching a check, the gate verifies the Rust and Cargo
releases and Cargo Clippy version selected by the login shell against
`rust-toolchain.toml` (HS2-YHG5HC). A mismatch reports the selected and expected
versions and stops early. Configure the pinned toolchain in that shell and keep
any existing Cargo lease or scratch wrapper in place.

For a focused local Rust invocation with the HS2-2DBD46 Cargo lease wrapper
installed, keep the same output ownership and pin both Cargo and its compiler
(HS2-69ETHC). Configure the absolute wrapper entry named `cargo`, the installed
toolchain bin for the version in `rust-toolchain.toml`, and the two resolved
output directories in separate variables. Put the wrapper directory first on
`PATH` and the pinned toolchain bin immediately after it. Use the wrapper's
configured entry path so it selects the Cargo operation through its basename.

In a dedicated noninteractive launcher, use `exec` to replace the launcher and
keep the invoked PID available for cancellation.

```sh
exec env \
  PATH="$(dirname "$HS2_FOCUSED_CARGO_WRAPPER"):$HS2_FOCUSED_RUST_BIN:$PATH" \
  CARGO="$HS2_FOCUSED_CARGO_WRAPPER" \
  RUSTC="$HS2_FOCUSED_RUST_BIN/rustc" \
  RUSTDOC="$HS2_FOCUSED_RUST_BIN/rustdoc" \
  CARGO_TARGET_DIR="$HS2_FOCUSED_TARGET_DIR" \
  CARGO_BUILD_BUILD_DIR="$HS2_FOCUSED_BUILD_DIR" \
  "$HS2_FOCUSED_CARGO_WRAPPER" nextest run --offline --locked "$@"
```

A programmatic launcher uses the same environment and invokes the wrapper
directly. The wrapper replaces itself with the selected Cargo on that PID and passes
both lease descriptors through exec. Preserve an inherited
`HOTSHEET_CARGO_LOCK_HELD` marker on nested calls. It carries cold-build
admission while the wrapper still acquires both shared output leases. A nested
caller that honors `CARGO` re-enters the wrapper. Keep any explicit
`--target-dir` consistent with the resolved target path.

HS2-F95Q28 recorded an absolute pinned Cargo invocation that bypassed the
wrapper. Its output directory was outside the temporary sweep roots. The
HS2-69ETHC synthetic check modeled two marker-owned roots with fake Cargo
executables. It verified that both leases survive while the configured
consumer is active and that cancelling the invoked PID allows later cleanup.

For a project with a configured development strategy, HS2-RRNZYN also requires a
reviewed version 1 JSON test plan after the implementation and before the gate:
`scripts/check.sh --test-plan /path/to/reviewed.json`. The plan names the qualified
ticket, current `tree` and `base` from `--plan`, sorted `changed_paths`, effective
`strategy` and `strategy_source`, behavior, risks, `reviewed_by`, `analyzed` and `proposed` stage
identifiers, and every selected and deferred `<cwd>::<command>`. Each selected
entry records a reason and nonnegative `estimate_ms`, or `null` with
`estimate_source: "unknown"` when no trustworthy history exists. The plan output
and receipt show the known estimate total and count of unknown checks; neither
turns an unknown into a zero-cost claim. Each deferred entry records
a reason and `ci_coverage`. An explicit override also names its author and reason.
The deferred list includes every unselected registered local stage, including
unaffected Rust, migrator, and spike checks in a web-only plan; each entry names
the covering CI job. Target-specific Windows, macOS, and arm64 code remains
separate platform evidence under `platformCfg` and needs the `Platforms` workflow,
not a claim that Linux x86 main CI executed those targets.
The checked-in gate computes the mandatory floor and checks the plan against its
actual selection; a plan cannot suppress a mandatory check.
Auth, claim, sync, session, checkout, and shared-state source changes also force
the shipped-flow browser contract and its fixture stage. Migration changes retain
their direct migrator suite in the mandatory floor. The plan is stored outside
the source tree under the Git common gate cache and its hash, selection,
strategy provenance, and risk rationale enter the exact-input receipt. The bare
push check reuses it only for that tree. A changed tree, diff, ticket, or strategy
requires a newly reviewed plan. An unconfigured project retains its existing
risk-selected gate without a plan. A configured strategy is resolved by the
current-source `hotsheet-cli development-strategy-resolve` capability; build the
CLI in the checkout if the installed binary lacks that command. Resolution fails
clearly rather than silently applying a different strategy. A failed local gate
cannot be waived by a green remote run.

The diagnostic text explaining whether a ticket came from `--ticket` or the clean commit
subject is excluded from the key; the qualified ticket, tags and effective settings remain
exact inputs, so a bare push check reuses the ticket gate's receipt (HS2-Q5XAAK).
Changing the budget or analyzed set changes the receipt key. The key also hashes the
build and browser environment, including the Playwright worker count, retry allowance and
quarantine opt-in (`HOTSHEET_PLAYWRIGHT_WORKERS`, `HOTSHEET_PLAYWRIGHT_RETRIES`,
`HOTSHEET_RUN_QUARANTINED`), because each changes what a browser run proves (HS2-XW38CB).
Each invocation holds the timing estimates it used to select its checks
while it revalidates the actual inputs and records the receipt. A later
invocation reads the latest shared estimates (HS2-JRCAGB).
A passing receipt names that timing snapshot, which is kept compressed and
content-addressed in the gate cache (the 32 most recent). When the latest
estimates move optional browser units so that the live plan has no exact receipt,
a later `--verify-receipt` or bare check on the same tree replans with each
receipt's own snapshot. It accepts the receipt only when that replan reproduces
the receipt's exact key (HS2-PTDKWV). Every other input stays in the key: tree,
input blobs, stage commands, policy and profile, tools, installed dependencies,
environment and platform. A changed input, a dirty tree, or a missing, corrupted
or mismatched snapshot still fails closed. A run that is not verifying reuses only
a receipt without runtime deferrals.
Gate code and config
changes still force the full fallback. The executor reports actual elapsed time
beside the budget after success or failure. Covering main CI checks the deferred
stages before completion. HS2-H86J3G owns live throughput measurement; HS2-DAA8AB's
selection replay is below.

Run additional browser checks when an actual shared routing/rendering/state change,
auth change, data format/migration, ambiguous dependency, or concrete failure needs
them. Record the reason in the ticket. A full local browser run is warranted for an
unresolved broad browser risk, rather than being a routine duplicate of CI. Visible
changes still receive real-app visual review at wide, medium, and narrow sizes,
including resize transitions. Overlapping tickets in an authorized batch share
one review of the combined result.

## Host-only verification

During a declared CI outage, preview with `scripts/check.sh --host-only --plan`
and run `scripts/check.sh --host-only` on the committed tree (HS2-B5GH05).
The gate selects all affected native stages without a planning or runtime
deadline. Add `--full` to select the full local catalog for the host. The
`--budget` and `--smoke` options are incompatible with host-only verification.

The plan, log and passing receipt name the host OS and architecture, omitted
platform matrix targets, and excluded cross-target checks such as the Windows
GNU Clippy pass on macOS. Verify the receipt by adding `--verify-receipt` to the original host-only
command with its selection arguments. Reviewed plans, when required
by the configured strategy, carry `"host_only": true`. Each mode uses its own
plan and receipt. The ordinary gate owns the root-gate marker. For a guarded
serial push during the outage, pass `--gate-arg=--host-only` and the same gate
selection arguments to `scripts/push.sh` so publication verifies the native
receipt (HS2-XAPR6V). Record the outage and local results in the ticket as
required by [the outage policy](34-development-strategies.md#ci-outage-fallback-hs2-8c276f).

## Evidence and push

The executor hashes the committed tree, baseline, toolchain evidence, selected
commands, and relevant tracked input blobs. Successful stage results can be reused
only when those relevant inputs match. Source/dependency, fixture/configuration,
lock/toolchain, or baseline changes invalidate evidence. Dirty inputs are rejected;
preserve local edits and verify the committed snapshot in a clean worktree.
Inputs are rechecked after every executed stage and at completion. Failure or
interruption stops execution and cannot produce a successful receipt. If a stage
fails to launch, both the local gate and the shadow executor report the executable
basename and system error code (HS2-6PH6EV). The diagnostic uses those two fields
so launch arguments, environment values, and machine-local directories stay out
of gate evidence.

A failed suite stage does not rerun the whole suite (HS2-5340N1). When a Playwright,
Vitest, or nextest stage fails and its fresh per-case report maps every failed case
to a rerunnable selector, the gate stores `stage-<key>.partial.json` beside the stage
cache. The selectors are a Playwright `/file:line` location (the stage's other options
are kept), a Vitest file plus an anchored full-name `-t` pattern, or a nextest
`binary_id(=…) & test(=…)` filter. The next attempt for the same stage key runs only
those cases, and earlier passing stages stay reused as before. If each requested case
passes, the stage passes and the cases are recorded as `flaky` in the stage record, the
receipt, and the log; each still needs a flake ticket. If some still fail, the record
narrows to them. An interrupted run, a missing or unreadable report, a nonzero exit
with no failed case, a file-level failure, an unexpected command shape, or a requested
case the narrowed run did not execute leaves no record, so the next attempt reruns
the whole stage. A changed stage key (tree, command, or inputs) also invalidates the
record. The gate never retries within one run; retries stay a CI-only policy.

The record is only as complete as the report. nextest's JUnit report lists only the
cases that ran, so a fail-fast cancellation used to leave most of the Rust stage out
of it, and a passing rerun of the few failed cases then recorded a receipt for cases
that never ran. The gate therefore always runs nextest stages, full and narrowed,
with `--no-fail-fast`, as CI does (HS2-RS0SYH). An interrupt can still produce a
JUnit report and the ordinary failure exit status. Before using that report to
retry individual cases, the gate checks that nextest selected and ran the same
number of tests, that the report contains that many distinct cases, and that none
was interrupted (HS2-664XN4). A missing count or incomplete report requires a full
stage rerun. Playwright can report an interrupted test or one that did not run
under its aggregate skipped status. The gate checks the recorded attempts and
requires an expected skip with a skipped result before treating a case as
intentionally skipped. A shell exit that encodes a signal also invalidates the
retry record (HS2-7KCRKQ). Playwright and Vitest stages set no failure limit.

When the selection runs a nextest stage, the gate first runs `cargo nextest
--version` and logs `cargo-nextest <version>` (HS2-9RG6X7). It logs a warning when
the version is below 0.9.145, the capture-pipe fix that removes false `LEAK`
markers (docs/12 §12.7.1, HS2-9NYMFS), or when the version is missing or
unreadable. The warning never fails the gate. The receipt records the result as
`nextest: { version, warning }`, so a leak marker in that run names its runner.
The version is not a receipt input: upgrading nextest reuses an exact receipt.
CI installs the latest release through `taiki-e/install-action@nextest`, which
is above the floor.

Receipts live under the Git common directory's `hotsheet-local-gate` directory.
The existing per-worktree `hotsheet-root-gate/<tree>` compatibility marker is written
only after successful verification. Push and its hook call the same executor;
`HOTSHEET_GATE_PASSED_TREE` no longer bypasses checks. The push script runs the gate
before opening the remote connection; the hook reuses valid evidence. A successful
covering main CI run is still required before ticket completion.

A qualified `--ticket` on a guarded push records phases only for a Git source
whose canonical store path matches the selected store. The push verifies the
returned ticket identity before editing it and uses the resolved native ID
for both phase updates (HS2-TXBXTT).

The main publishing reservation reads its Git ref once and then reads the captured
immutable object (HS2-W110HQ). A release or replacement between those reads cannot
turn a valid snapshot into an ambiguous-ref failure or substitute another owner's
record. An absent ref permits admission; Git failures and malformed records remain
errors. Compare-and-swap acquisition, renewal and release still decide ownership.

HS2-BYDMV4 distinguishes quiet unresolved lookup from proven absence. Only a quiet
failed OID lookup uses Git's typed `show-ref --exists` result: missing status 2 is
absence at that later instant only if Git's own loose-ref path is absent. Git can
return status 2 for a directory at that path, which blocks acquisition; this
physical collision fails closed without reading ref contents. Present status 0 is
unresolved, and other outcomes
fail closed. Ordinary status-2 diagnostic text is not language-parsed; subprocess
errors, signals and unexpected output are not absence. Git installations without
that capability fail with an explicit support/readability error, not a guessed
minimum version or a quiet-missing assumption. A captured valid OID never uses
this fallback and is still read only as an immutable blob.

Only acquisition may retry unresolved presence, within its existing one-second
contention cadence and ten-minute budget; persistent unresolved presence reports
an actionable ref-inspection error. Owner verification, renewal and release fail
closed. Zero-OID acquisition and expected-old-OID updates/deletes retain their CAS
fences. The retained fourteen-case matrix used different Git binaries reporting
the same Apple Git version; it is not cross-version or ref-backend verification.
Real-Git and interleaving regressions run against the local Apple Git 2.54 files backend.

## Batch smoke profile (HS2-9G0M3V)

`scripts/check.sh --smoke` is the one gate of a batch integration push, and of a
ci-staged push to the integration branch (HS2-GT57BQ). A ci-staged promotion of
`main` runs no local gate: the green CI run on that exact staged SHA is its gate. It runs
exactly the stages declared in `scripts/gate-smoke.json`: build or compile, lint, and
a fast sanity set. It never expands to affected suites, and the declaration refuses
browser suites (`playwright`, `test:browser`, `test:e2e`). Each stage declares only a
`cwd`, a `command` and a `reason`; duplicates and unknown keys are refused. Today's
set:

- `cargo fmt --all --check` and `cargo lint` (every Rust target compiled and linted);
- `node scripts/sync-role-skills.mjs --check` and `cargo nextest run -p
hotsheet-plugins` (skill, plugin and mirror contracts);
- `npm run format:sources:check`, `npm run lint:web` and `npm run typecheck` in
  `clients/web`.

The profile cannot be combined with `--full`, `--ticket`, `--tier`, `--t2-stage` or
`--budget`. Its receipt is exact for the whole tree, under its own `smoke` profile
and tier, so it is never reused as an affected-gate receipt, nor the reverse. It never
writes or clears the `hotsheet-root-gate/<tree>` marker that serial prerequisite
resumption reads. `--plan` lists every other `check-full.sh` stage as deferred to the
batch CI run. `scripts/push.sh` accepts `--gate-arg --smoke` only for a live batch
integrator, and requires it for a multi-assignment push. See
[05 §5.9.1 batch integration](05-ai-tool-plugins.md#batch-integration-hs2-9g0m3v).

## Timing history (HS2-TCCKRZ)

`scripts/check.sh --timings` prints recent stage and test-file cost estimates and
HS2-5RDMEV outcome observations as JSON. The estimator still uses only completed
successful work: the latest 20 samples per stage/file key, local samples preferred
over CI, nearest-rank p75, and `null`/`unknown` for an unsampled key. A separate
bounded ledger in `hotsheet-gate-timings.json` under the Git common directory
records up to 20 gate attempts. Each attempt has a cohort, hashed host id, OS,
selected and deferred checks, and reached check outcomes. A started check is
provisionally interrupted, so an abruptly stopped gate retains its last reached
check; a completed check replaces that provisional outcome. Receipt and stage-cache
reuse are `reused`, never a fast pass. Summary distributions separate pass and
failure wall times (p50, p75, p90), plus pass/fail/skip/reused/interrupted counts,
selected/deferred denominators, and unknown unsampled checks. The JSON export
includes separate per-cohort check and case summaries so CI and selected local
worktrees are not pooled as one sampling population. First failure still
stops the gate and exact-input receipts are unchanged. File times sum test durations,
so parallel execution means they are not a gate wall time.

Runner reports add test-case identities and outcomes when present. Vitest and
Playwright stages write temporary JSON under ignored `target/`; nextest writes
JUnit. Case titles are hashed and only safe project-relative source paths and
metrics enter the history. Raw failures, user data, and machine-local paths are
discarded. The `clients/web/scripts/lint-web-observations.mjs` helper is the
`lint:web` entrypoint (HS2-9N8ZMD); it records the existing ESLint, catalog, and
UI doctor order and first-failure behavior. Doctor
JSON supplies catalog, ESLint, analyzer, and optional browser stage
outcomes. The doctor report does not provide per-stage wall time, so that duration
remains unknown. The entrypoint and its static policy assertions passed the real
lint command and exact-tree gate; covering main CI supplies full browser regression.
When the doctor step fails, the helper prints each diagnostic of its report as
`<severity> <id> <file>:<line>:<column> <message>` (or says the report is missing
or empty) to standard error, so a local or CI failure names its cause without
opening `target/lint-web-doctor-report.json`; a passing run prints nothing more
(HS2-52W4TK). These lines go to the terminal only, never to the timing history.

### lint:web cost (HS2-N3XBS3)

Two changes cut `lint:web` without narrowing any rule, threshold, or warning budget:

- **ESLint pass reuse.** Before ESLint runs, the entrypoint hashes every file under
  `clients/web` that the pass can read. It skips the ESLint config's ignored directories
  and `.kerf-cache`, plus CSS, raster image, video, and font files. TypeScript types
  those files through `vite/client` ambient modules, and no lint rule reads them. The hash
  also covers npm's installed-tree record (`node_modules/.package-lock.json`) in the
  package and in every directory above it, the ESLint arguments, and the Node version. If the hash equals the one recorded after the last passing run, ESLint is
  skipped and the check is recorded as `reused`. A pass is recorded only when the inputs
  hash the same after the run as before it. Any failure, and any run with reuse off,
  deletes the record. ESLint's own `--cache` stays off: with type-aware rules, an edit to
  one file can change the findings in an unchanged file that a per-file cache would skip.
  Reuse is local only. `CI` set, or `HOTSHEET_LINT_WEB_REUSE=0`, always runs ESLint, so
  CI's run is unchanged.
- **One TypeScript check.** `lint:web` runs the doctor with
  `target/lint-web-doctor-config.json`. That is `.kerf-ui-doctor.json` with only the
  `typescript` stage off. Every runner of `lint:web` also runs `npm run typecheck`
  (`tsc --noEmit`): the affected gate, where `web_lint` is always selected with `web` and
  a typecheck is a budget floor; `gate-smoke.json`; `check-full.sh`; and the CI web step.
  `tsc --noEmit` checks a superset of the doctor's program, because the doctor drops
  gitignored files. A policy test pins every runner. `npm run ui:doctor` keeps its own
  TypeScript stage.

The doctor still runs `--full`. Its `--changed` mode narrows TypeScript and ESLint
findings to the changed files, and Kerf's guidance reserves `--full` for gates. Most of
the remaining doctor cost is the `kerfjs/ui-wiring` rule, which re-reads the application
module graph once per linted file. That is filed upstream as KF-3J0GC6 and is not worked
around here. Measurements are in
[lint-web-performance-2026-11-26.md](lint-web-performance-2026-11-26.md).

CI uploads available nextest/Vitest reports on success or failure as
`gate-timing-reports`, with run and attempt metadata, and uploads the merged
Playwright JSON when available as `browser-timing-report`. Download artifacts
from one run into one directory. The GitHub jobs API adds per-step start/end,
outcome, and skipped steps without copying raw logs:

```sh
gh run download <run-id> -n gate-timing-reports -D target/ci-timings
gh run download <run-id> -n browser-timing-report -D target/ci-timings
gh api 'repos/Small-Tale/hotsheet2/actions/runs/<run-id>/jobs?per_page=100' > target/ci-timings/jobs.json
scripts/check.sh --import-ci-timings target/ci-timings
```

For a timed-out full browser shard, download `playwright-progress-<shard>`
from that run (HS2-BQ86NN). This JSONL file is written as the shard starts and
finishes attempts. Each record carries the test ID, relative file and line,
worker, retry number and timing. An attempt start without a matching end
identifies work still in flight when the runner stopped. A run end records
whether Playwright finalized and how long the shard ran. The progress file
is diagnostic evidence alongside the blob report.

The same progress files feed the duration-balanced shard plan (HS2-ZZ17V8,
[12](12-code-organization-and-testing.md)). After the coverage check, the
merged-report job's "Browser shard timing drift" step (HS2-TZ98BM) replans
the run's listed tests from `.github/playwright-shard-timings.json`. It then
compares each planned shard with that run's measured first-attempt
durations and writes a planned-against-measured table to the step summary.
The step emits a warning, never a failure, when:

- the heaviest and lightest measured shard totals differ by more than 20%; or
- more than 10% of listed tests have no measured timing. Each shard's plan
  summary also gives this warning.

Each shard runs on its own runner, and runner speed alone varies by about
20%, so one warning can be noise. When the warning repeats across green
`main` runs, refresh the timings in a normal ticket commit:

```sh
node scripts/playwright-shard-timings-refresh.mjs
```

The script lists the newest successful full `CI` runs on `main` (push or, since
HS2-WKEN4X, `workflow_dispatch`) with `gh`. It
downloads each run's `playwright-progress-*` artifacts and skips runs whose
artifacts have passed their 7-day retention. It regenerates the file from the
five newest runs that still have progress, and fails if fewer than three do.
Use `--runs <n>` to change the count, or repeat `--run <id>` to pin exact
runs. Every pinned run must have progress. The source line lists the run ids
in ascending order, so the same runs always produce byte-identical output.
The script prints how many tests were added, removed or changed by more than
25%. It never commits or pushes; review the diff and commit it like any other
change. The manual equivalent is still available:

```sh
gh run download <run-id> -p 'playwright-progress-*' -D target/shard-timings/<run-id>
node scripts/playwright-shard-plan.mjs timings target/shard-timings \
  --source 'median first-attempt duration from main CI runs <run-ids>' \
  --out .github/playwright-shard-timings.json
```

For an interrupted local progress recording, the manual timing command retains
complete records and reports an incomplete final JSON fragment it skipped. A
valid final record also counts without a newline. Malformed complete records and
inputs to the automated refresh still fail validation (HS2-P8N19Y).

The file is generated data: the shard guard test rejects hand edits,
non-canonical ordering and non-positive durations. Stale timings only
unbalance the shards. Coverage stays complete because the last shard runs
everything that the other shards do not name.

Before installing the Linux browser prerequisites, including the native build
packages, a bounded InRelease probe ranks the Ubuntu archive mirrors for that
runner (HS2-VK3FC7). Canonical remains first when its signed index is reachable.
Azure goes first when it alone answers. The runner's APT configuration limits
HTTP and HTTPS connection and data inactivity to eight seconds per attempt,
including when a reachable index is followed by stalled package downloads.
APT verifies the indexes and packages within the existing install deadline.

The import accepts `nextest-junit.xml`, `vitest-report.json`,
`playwright-report.json`, `manifest.json`, and optional `jobs.json`. Failed
reports contribute outcome observations but never success-cost estimates.
Run/attempt/job identities deduplicate repeated imports while preserving a new CI
retry as another attempt. Local samples take precedence over CI samples; CI
estimates are a different-host seed and must be scaled or distrusted by any
budget planner. Import and `--timings` never create gate receipts or change test
selection. A missing report or step duration remains unknown rather than zero.

## Periodic gate review (HS2-6QEZB0)

After importing the latest CI artifacts, run the headless review from any checkout:

```sh
HS2_GIT_COMMON=$(git rev-parse --git-common-dir)
node scripts/gate-review.mjs --history "$HS2_GIT_COMMON/hotsheet-gate-timings.json"
node scripts/gate-review.mjs --history "$HS2_GIT_COMMON/hotsheet-gate-timings.json" --format json --source ci --sort failures
```

`--os`, `--cohort`, and `--area` select comparable slices; `--sort cost|failures|name`
orders the hierarchy, and `--period-days N` compares the latest two N-day windows
anchored to the newest observation in each cohort. The JSON export contains
area → stage → file → hashed case identifiers, pass/fail/skip/reused/interrupted
counts, selected/deferred denominators, safe failure categories, observed CI
retry and fail-then-pass counts, p50/p75/p90, sample counts, and observed compute
time. File and case compute durations may overlap; never add them as gate wall time.
Nextest case identities name a binary and test, without a reliable case-to-source-file
link in the ledger. The report groups them under `unknown-source-file`; separately
mapped Rust file observations remain visible without a fabricated join.

Review the report weekly after a covering CI run, while the relevant observations
are still inside the rolling 20-attempt ledger. Keep any exported snapshot local and
delete it when the review is done; do not commit identifiers or machine paths.
Fewer than five observations in a cohort are marked sparse, and period trends need
at least two observations in each period to be comparable. These selected local
worktree and CI attempts are not a representative failure-rate sample. The ledger
does not identify runner concurrency or warm/cold state; both remain unknown,
while receipt reuse is explicit. A fail-then-pass observation is not a population
flake rate or proof that a check found a product defect. Hashed stage labels without
a safe command mapping remain unknown. Attempts before the observed `lint:web`
entrypoint ran have no lint substage observations.

## Measurement and limitations (2026-10-28)

The current UI batch's full package gate passed 2,225 Rust tests, 2,806 web unit
tests, 115 root script tests, and 539 coverage rows in roughly nine minutes on a
shared host. Its full local browser run took 35 minutes: 1,016 passed, 13 skipped,
and one obsolete assertion expected the magnified frame to differ from 5:3.
HS2-KR0C0B intentionally changed that aspect. Correcting the assertion retained
containment and PTY checks; the affected terminal suites then passed 16/16 in
1.5 minutes. This was a test-expectation mismatch, not a missed production defect.

Synthetic package selection, receipt invalidation, failure propagation, hook, and
instruction tests pass. HS2-FCCRCK's prior historical model estimated about 70
seconds per integration from package omission; this is not a measured throughput
gain. The shared-host timings are indicative wall observations, without a CPU
breakdown or a matched control. Claim-to-completion time and CI delay are recorded
on HS2-RS0FFT after shipping. HS2-H86J3G retains independent-session throughput
measurement. Neither synthetic selection proof nor a green CI run establishes zero
missed regressions. No customer content was copied.

## Selection replay against CI escapes (2026-12-09)

HS2-DAA8AB was meant to compare selected and full local gates on a quiet host
before selection could shorten a required gate. CI First (HS2-ZGS7JP, 2026-11-23)
settled that policy question the other way: the local gate is best effort and the
covering main CI run is the gate. A local miss now costs a red main run and a fix
forward. The quiet-host timing pairs and full-gate flake check therefore guard no
decision and were not run.

What was checked instead is whether today's planner selects the checks that real
main CI escapes failed. For nine culprit commits from 2026-12-03 to 2026-12-09
(each named by a later fix-forward commit), base and head were rebuilt as `C^` and
`C` with the current `scripts/`, `clients/web/scripts/`, package manifests,
lockfiles and `.hotsheet2/settings.json` overlaid on both, so the diff is the
culprit's own. `scripts/check.sh --plan --base <base>` then ran in a scratch
worktree. The failed tests came from each run's `gh run view --log-failed`. Failures
from other commits in the same run were excluded.

| Culprit                | Failed check                                                       | Today's plan                        |
| ---------------------- | ------------------------------------------------------------------ | ----------------------------------- |
| 70ff80cc9              | web `eslint-policy` one-entry-per-module                           | selected (`test:unit` floor)        |
| d071235f7              | web `interaction-wiring.test.ts`                                   | selected (`test:unit` floor)        |
| 3739d3d63 (Rust route) | web peer-gateway router coverage                                   | selected (`test:unit` floor)        |
| c4acfee9e              | `ux-demo` Z3FMEZ specimen count                                    | selected (floor)                    |
| ca911ea18              | `ux-demo` compact terminal ticket rail                             | selected (kept module case)         |
| 71db32701              | `ux-demo` Z3FMEZ count; `providers` warm switch                    | selected; deferred (kept-case cap)  |
| d1a04be2c              | `ux-demo` Z3FMEZ count; `ux-demo` chat model menu                  | selected; deferred (unknown cost)   |
| 5b4f17b24              | `project-startup` aggregate counts                                 | deferred (unknown cost)             |
| 6348ea8ae              | 1 `ux-demo` TicketSearchField case; 3 others; WorkspaceHeader help | selected; deferred; **not in plan** |

Of 15 attributable failures, the plan selected 8 and listed 6 as deferred to CI,
which is CI First working as designed (a selected stage can still be clock-deferred at
run time). One was a real selection gap: a module
that renders another block's BEM element (`ticket-search-field__help`) did not
own that class as a hook. HS2-HPT7HX closed it. The same replay of 6348ea8ae
now keeps "organizes search syntax help in the WorkspaceHeader demo" in the
changed-module `ux-demo.spec.ts` grep stage. The `dom-pilot` failure fixed by
b7e666793 and the parallel-landing type error fixed by 8915ff9ac were not planner
misses: `test:unit` runs every Vitest project, and the type check is a floor stage.
This is a correctness replay, not a timing or flake measurement.
