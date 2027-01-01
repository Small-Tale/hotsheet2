# Development and testing strategies

HS2-BF79YX defines one versioned project policy in `.hotsheet2/settings.json`, under `development_strategy`. It is shared by every client of that checkout. The setting is independent of browser storage and machine-local settings. An unset policy preserves the existing integration-policy default and risk-tier local gate behavior, so upgrading does not silently change a project. Its effective report says `source: unconfigured-project` and `local_gate: risk-selected`; integration is the existing `integration_strategies.default` (`serial` unless separately configured). Explicitly setting Ticket Assured instead says `source: project`, `integration: serial`, and `local_gate: full-local`. A newly selected policy applies to future work; an active integrator generation retains the strategy it registered with.

| Preset                            | Use case                                   | Integration                       | Local verification                                                                          | Main boundary                                                        |
| --------------------------------- | ------------------------------------------ | --------------------------------- | ------------------------------------------------------------------------------------------- | -------------------------------------------------------------------- |
| Ticket Assured (`ticket-assured`) | Highest per-ticket confidence              | `serial` when explicitly selected | Full local gate when explicitly selected; existing risk-tier selection for an unset project | Push a verified ticket, then use its covering CI run                 |
| Steady Main (`steady-main`)       | Targeted local work with a green main goal | `ci-staged`                       | Targeted affected checks, preserving mandatory T2 selection                                 | Promote only an exact green staged SHA; goal defaults to 360 minutes |
| Risk Guided (`risk-guided`)       | Select checks by ticket risk while staging | `ci-staged`                       | Existing T0/T1/T2 risk and explicit testing tags                                            | Promote only an exact green staged SHA                               |
| CI First (`ci-first`)             | Keep local load low; CI batches pushes     | `serial`                          | Best effort: affected checks within a strict budget (10 minutes by default), every tier     | Push to main without a full-gate receipt; CI is the gate             |

The green-main goal is an operational target, not a timer that promotes red or untested code. Every preset except CI First requires an exact green SHA before main promotion, and every preset requires attribution of red CI before ticket completion. A preset cannot disable a required risk-tier, browser, platform, or native check. HS2-GT57BQ defines the staged batch and promotion mechanics; HS2-SVD5WA governs required local verification and recovery. A release train (HS2-RCKZSE, [below](#release-train-hs2-rckzse)) defers promotion to scheduled or commanded departures.

## CI outage fallback (HS2-8C276F)

Activate host-only verification automatically when the maintainer or provider
reports that CI is unavailable, or when an outage prevents starting or checking
the required runs. A failed or pending run follows the configured strategy.

Run `scripts/check.sh --host-only` for all affected checks for the current
machine's OS and architecture (HS2-B5GH05). The gate selects affected native
checks without the CI First time limit. Skip remote CI and every non-local
platform check, including cross-target checks. Keep the repository's test
isolation, review, and publication safeguards. See
[affected local verification](29-affected-local-verification.md#host-only-verification)
for planning and receipt verification.

For ordinary serial publication during the outage (HS2-XAPR6V), use the
host-only selection for both the gate and guarded push. From the clean, committed
checkout, set `ticket` to the ticket slug or qualified ID and run these commands.

```sh
scripts/check.sh --host-only --ticket "$ticket" &&
  scripts/push.sh --standalone --gate-arg=--host-only --gate-arg --ticket --gate-arg "$ticket"
```

Forward the same selection arguments, including an explicit base or full mode
when used. The publisher and pre-push hook verify the matching host-only
receipt through their existing exact-tree checks, including when the configured
strategy is CI First. The clean-checkout, main-writer reservation, fast-forward,
and remote confirmation checks still apply.

Record the outage evidence, exact verified tree, host OS and architecture,
commands and results, and omitted targets and checks in the ticket. Record the
confirmed remote commit after publication. The host-only receipt applies to
the explicit host-only push. Ordinary pushes retain their configured admission.
A publication path that requires an actual CI run remains pending at that boundary.
Resume the configured strategy when CI is available again.

HS2-ZACTSP adds a historical staged CI attempt verifier in `scripts/ci-gate.mjs`.
It checks an explicitly reviewed GitHub.com repository, staging branch, full
local commit, run ID and attempt. A verified result names the successful
direct `CI` push for that exact staged commit and attempt. The existing
promotion gate still checks current stage eligibility. [GitHub Actions attempt endpoint](https://docs.github.com/en/rest/actions/workflow-runs#get-a-workflow-run-attempt)

HS2-0BJ1A3 projects the Steady Main goal from the durable staged-batch ledger. `coordination batch-status` reports `cadence.goal_minutes`, the last green main promotion and next target as Unix seconds, the oldest staged batch and age, CI failures and correction wall time since the last promotion, tickets promoted in the rolling goal interval ending now, a green CI candidate, and an action or missed-goal reason. A green candidate still requires the promotion wrapper's current-main and fast-forward checks; status alone does not prove it can move main. The Workers view shows the same source-scoped goal, last promotion, next target, and staged action. A policy-only goal change advances its event cursor; the app compares target time locally when rendering, without periodic network requests. A strategy write through the server (`PUT .../development-strategy` or `.../integration-strategies`) also publishes a `development_strategy_changed` change event for the checkout, so a waiting Workers long poll reads again at once instead of waiting for the platform file watcher to report the settings file, which a busy machine delivers late (HS2-A8HP69). Before the first recorded promotion, last promotion and target are unknown, so there is no missed-goal reason yet. A missed target prompts attribution, re-staging, or promotion of an already green exact SHA; it never weakens the fast-forward, CI, or ticket-completion fence. CI lookup outage reports `ci_unavailable` and leaves the ledger and main unchanged; the durable status groups a pending or unavailable lookup as `staging_ci_pending_or_unavailable` because it cannot infer the transient outage from ledger history alone. Ongoing claims and staged work continue while CI runs. Release-train scheduling remains HS2-RCKZSE.

## CI First (HS2-ZGS7JP)

CI First is for a project that would rather let CI batch the full suite than tax the developer's machine. It is selectable by any project with `development-strategy-set --preset ci-first [--best-effort-budget-minutes <1-1440>]`, the REST policy field `best_effort_budget_minutes`, or Settings › Development strategy. Its effective selection reports `integration: serial`, `local_gate: best-effort`, `local_budget_minutes` (10 unless configured), `push_without_receipt: true` and `require_green_main_sha: false`; `attribute_red_ci_before_completion` stays true.

- **Local verification is best effort.** `scripts/check.sh` plans the affected checks within the budget for every tier, T2 included: no analyzed `--t2-stage` selection and no reviewed `--test-plan` is required, although both are still accepted (an analyzed stage becomes an additive request). A ticket's `test-budget:<duration>` tag can only shorten the budget. The gate starts stages in plan order and stops starting new ones once the budget has elapsed; an unstarted stage is deferred to CI, listed in the output, and recorded in the receipt's `bestEffort` block (`ran`, `plannedDeferred`, `runtimeDeferred`, `budgetMs`, `actualMs`) and `deferred` list. A stage that ran and failed still fails the gate. A rerun on the same inputs reuses the passed stages and spends a fresh budget on the deferred ones.
- **The push goes straight to main.** `scripts/push.sh` resolves the effective strategy with the same ticket, session and project precedence as the gate. Only when it is `ci-first` does an ordinary main push proceed without an exact-tree receipt; the reservation records this so the pre-push hook does not demand one either. The clean-checkout, fast-forward, main-writer reservation, coordination-pool and remote-confirmation checks are unchanged, and `--standalone` is still required beside an existing coordination pool without a live integrator. Every other preset, and a strategy the push cannot resolve, keeps the receipt requirement. This makes the `--standalone --skip-tests` override a policy-backed normal path instead of a per-push exception.
- **CI is the gate.** After the push the ticket enters `final_testing`, and the covering main CI run (`node scripts/ci-gate.mjs status --covers <sha>`, through the HS2-3R9V0R watch) decides completion. Use `node scripts/ci-first-attribution.mjs --run <red-run-id> --store <linked-store> --report-to <ticket-slug>` at the registered project to attribute a red run to the tickets pushed since its last green revision (HS2-H21PJS). Report the finding in the session and repair forward.
- **Receipt-required recovery (HS2-KW2R9T).** Set `development_strategy.ci_first_circuit_breaker` to an object with `max_red_batches` (1–100) and `max_red_minutes` (1–10,080). The headless setter accepts `--ci-first-max-red-batches` and `--ci-first-max-red-minutes`. Setting either enables the breaker with existing limits or defaults of two commits and 120 minutes. Use `--clear-ci-first-circuit-breaker` to restore ordinary CI First behavior. The strategy report includes the configured thresholds when CI First is effective.
  - **Full CI evidence.** Each ordinary gate and push reads the effective GitHub origin's full main workflow over HTTPS with Node's bundled certificate store. GitHub public runs are available anonymously. Private repositories use an explicit Actions-read `GH_TOKEN` or `GITHUB_TOKEN` from the process environment. Receipt-free publication requires the effective origin GitHub identity and the same live main tip at protected preflight. If CI evidence is unavailable, the gate reports why and requires the receipt.
  - **Trip and reset.** Either the count of distinct failed main commits or time since the first uncovered observed failure can trip the breaker. The newest verdict for a SHA determines its status. A failed rerun keeps the elapsed interval of the earlier observed failure. An observed trip is recorded in the checkout's shared Git directory. A successful full run covering the recorded recovery commit clears it once newer failures are also covered. Pending, cancelled, quick and Platforms runs leave the decision intact. Recovery uses the reviewed risk-selected plan and exact-tree receipt.
- **Worktree cleanup proves the shipped patch, not a receipt (HS2-9KY275).** `scripts/verified-worktree-cleanup.mjs` normally requires the shipping tree's exact-tree gate receipt in the ticket worktree. When a direct ticket worktree has none, cleanup resolves the strategy with `coordination development-strategy-resolve`, passing only the ticket's own `development-strategy:` tag (a cleanup session's preference never relaxes the proof). Only `ci-first` with `push_without_receipt: true` replaces the receipt with this proof: the source branch has no merge commit, and every one of its commits has a commit on the live `origin/main` since their merge base with the same verbatim patch id (`git patch-id --verbatim`); HEAD is the named shipping commit's ancestor or has the same verbatim patch id. Patch identity keeps whitespace, so a restack that shipped a different string literal, indentation or tab refuses, and a Git without `--verbatim` refuses too (HS2-EA6DWX). A restacked commit qualifies but a conflict-edited one does not; the shipping commit is on `origin/main` and its covering `main` CI is green (red or pending refuses). Ticket identity and completion, no live claim or active handoff, the canonical ticket worktree path, branch and HEAD subject, a clean unlocked worktree, no live handles and no dependent checkout are all still required. The durable cleanup intent records `proof: ci-first-patch`, and the branch is compare-and-deleted only after the patch check passes again, including on an interrupted retry. A reviewed nonbatch code handoff (`--operation`) whose integrator has no receipt for the shipping tree uses the same strategy resolution and patch proof in place of that receipt, and still requires its durable integration record, reviewed proposal mapping and `refs/hotsheet/integration-source/<sha>` archive ref (HS2-77QE0T). A dispatcher code handoff integrated serially has no legacy proposal and no batch ledger member. Under this proof it is mapped instead by two independent records naming the same source commit: the coordinator's frozen handoff commit and the integrator's durable integration record for that exact operation, ticket, source and shipping commit. Its canonical ticket worktree and archive ref are still required (HS2-KVDCP3). A ledger member, when one exists, must still match, and without CI First the missing member still refuses. A batch handoff keeps its exact smoke receipt, and every other strategy or an unresolvable strategy keeps the receipt requirement.

When GitHub's branch listings omit a workflow run, use
`node scripts/ci-gate.mjs status --covers <sha> --run <id>` with the run's numeric
ID (HS2-GX570J). The direct lookup requires a completed, successful CI run from
a push to the selected branch and verifies commit ancestry in Git. It uses the
checkout's repository context even when `GH_REPO` is set.

Main CI keeps only the newest pending run (HS2-FFHHCX). The `CI` workflow's
concurrency group lets a run in progress finish and replaces any run still
queued when a newer run arrives, because the newest green run covers every
older commit.

**CI cadence (HS2-WKEN4X).** GitHub flagged the organization on 2026-12-09 and
stopped starting runs. Main had been running the full `CI` suite, about 251
runner-minutes, about 90 times a day. A push to main now starts `CI quick`
(`.github/workflows/ci-quick.yml`):

- Its `cadence` job (`scripts/ci-cadence.mjs`) dispatches a full `CI` run on
  main when none started in the last 120 minutes. It then skips the cheap
  jobs, because the full run covers them.
- Otherwise it calls `ci.yml` with `quick: true`. That runs only fmt, clippy
  and tests, the Windows cfg clippy and the live-server suites; the WebKit
  popup, coverage and Playwright jobs are skipped.
- The 2-hourly schedule dispatches a full run only if main's head has none
  and no full run on main started in the last 120 minutes (HS2-8MQ8WH). A
  scheduled check inside the window skips dispatch and cheap jobs. A direct
  `ci.yml` dispatch is an explicit operator action outside this cadence.
- Queued, running and failed full runs count as started. A cancelled one does
  not.

Every `CI` run is full, so the gate readers accept a `CI` run on main from
`workflow_dispatch` (or a push run from before the change) and never a
`CI quick` run. These readers are `scripts/ci-gate.mjs`, the completion,
cleanup, batch, throughput and shard-timing scripts, the managed-publication
verifier and the Jobs GitHub watch.

A ticket waits for the next eligible push or scheduled check. If a scheduled
check falls inside the cooldown and main stays idle, the next scheduled check
can dispatch the run. The covering check reads the newest green run. The
`integration` branch and pull requests get one group per commit, so every
staged SHA still has its own run.

## Release train (HS2-RCKZSE)

A release train is ci-staged integration in which `main` moves only when a train departs, at a scheduled time or on an explicit command, never after every green run. Use it for release preparation and freezes, for projects where others build from `main` and want few, deliberate changes, or for a nightly agent run with a morning review.

**Policy.** A custom development strategy with `integration: ci-staged` adds `release_train`:

```json
"release_train": { "schedule": { "time_zone": "America/New_York", "local_time": "17:00", "recurrence": { "kind": "weekly", "start_date": "2027-01-04", "every": 1, "weekdays": [1, 2, 3, 4, 5] } } }
```

The schedule uses the recurrence and time-zone engine shared with command schedules and orchestration triggers. Without a `schedule` (`"release_train": {}`), only a command sends the train. A train needs ci-staged integration. Holding one raises the policy to `version: 3`; `development-custom-set` writes the lowest version that holds the policy. Older executables refuse version 3, so they never promote around a train. Add the strategy with `hotsheet-cli coordination --project <checkout> development-custom-set --name <name> --file <json> --select-default`.

**Departures.**

- A **scheduled** departure is the latest schedule occurrence after the last promotion; before the first promotion, the first staged batch's open time stands in for it. It is computed from the schedule and the batch ledger, so a restart recomputes it, and occurrences missed while nothing promoted collapse into one departure (`coalesced`).
- A **commanded** departure (`hotsheet-cli coordination --project <checkout> train-depart [--requested-by <who>] [--reason <text>]`, "ship it") is recorded in the batch ledger, which then becomes `version: 4`. Repeating the command while it is open records nothing new.
- A departure stays **open** until a green staged tip is promoted. Its id (`schedule-<occurrence>` or `command-<time>`) is the shared train id that every batch promoted on it records (`staging.train`).

**Promotion.** At a departure the integrator:

1. checks out the newest green staged tip (`ready_commit`);
2. runs `scripts/check.sh --full` on it (one full local gate on the train tip);
3. confirms the exact SHA's CI is green, which the ledger's green state already requires;
4. promotes with `integration-batch.mjs promote`, which fast-forwards `main`;
5. completes every ticket on the train, naming the train id.

`scripts/push.sh --promote` refuses when no departure is open, when the checked-out HEAD is not the promoted tip, or when the tip has no `--full` receipt. Projects whose committed policy declares no train never ask for this check, so plain ci-staged promotion is unchanged.

**A red tip at train time.** `main` stays where it is: the status reports `blocked: red_tip`, or `tip_in_ci` or `no_staged_work`. The departure stays open, and the train leaves once a green tip exists: late rather than skipped. A **partial train** leaves with the newest green tip and its green ancestors. Batches stacked above it, still in CI or red, wait for the next departure.

**Status.** `coordination train-status` prints `release_train`, or `null` without a train:

- `scheduled`;
- `open_departure`: `id`, `source`, `at` and `coalesced`;
- `next_departure_at`;
- `ready_batch` and `ready_commit`;
- `pending_tickets`;
- `blocked`;
- `last_train`.

`batch-status` adds the same object as `train`. `status`, `next` and the Workers view (`GET /checkouts/{id}/workers`, MCP `hotsheet_workers`) report it under `batches.train` and `train`.

**Waking.** An integrator's `coordination next` wait takes the next scheduled departure as a one-shot deadline, like a claim expiry, and a commanded departure wakes it through the batch ledger write. Nothing polls on an interval. The departure changes the snapshot cursor once, at its instant.

**In the app (HS2-15VJSS).** `POST /checkouts/{id}/release-train/depart` (body `{ "reason"?, "connection_id"? }`) is the REST form of `train-depart`: it answers the open departure, an already open one unchanged, 409 without a train and 400 for an unusable reason, and wakes the Workers long poll. The Workers view shows a **Release Train** block per source with **Depart Now…**, which confirms first. Project Settings → Development workflow edits a CI Staged custom strategy's train: **Release Train**, then **Scheduled Departures** with the shared recurrence fields. See docs/06-clients.md.

## Main push timing (HS2-353K21)

The Hot Sheet 2 shared `push_policy` is `push-per-batch`. Before the December 9
cadence change, main triggered 83–93 full runs a day at about 251 runner-minutes
per run. From December 13 at 02:38:05 UTC to December 14 at 02:38:05 UTC, the
project recorded 10 full runs and 122 push-triggered `CI quick` runs. Of those
quick runs, 84 were cancelled. Fewer main updates reduce that per-push churn.

Gate each ticket under its effective strategy and record its local commit in
the ticket before holding the clean series. Flush it at queue drain and before
ending the session. While
the queue remains active, wait at least 60 minutes from the last main push
before flushing another series. This is queue guidance because the operator
knows when the queue drains.

Use the regular protected `scripts/push.sh` to publish the clean series and
verify the remote. CI First still selects serial integration. An active serial
coordinator's single-assignment fence still applies. Publishing a held series
through the ordinary main path requires authority for that checkout and no
conflicting integration fence. The separate `batch` and `ci-staged` integration
modes retain their own commands and gate requirements.

After verifying each ticket's commit on remote main, set that ticket to
`final_testing`, record its own `CI gate commit: <full-sha>`, and release it.
A full green main CI run may cover every published ticket in the series by
ancestry. Confirm coverage separately for each recorded commit. Existing
receipt rules and red-CI attribution continue to apply.

## Cooperative publication ownership (HS2-BZ36JS)

This opt-in protects managed publication to this repository's `origin` branches `main` and `integration`. Install the current tracked Git hooks in every participating clone and set `git config --local hotsheet.managedPublication true` in each. Linked worktrees share that clone's setting and identity. Ordinary publication in clones with the opt-in unset follows the existing strategy. Other staging branch names and remote aliases are outside this pilot.

Use `node scripts/main-integration-window.mjs publication status` to read the owner marker and the two code ref tips. For a new group of participating clones, the designated integrator runs `node scripts/main-integration-window.mjs publication claim unowned`. Only one clone wins. For a planned handoff or recovery after owner loss, the incoming integrator inspects the current marker, remote refs, covering CI, and pending ledgers with the outgoing integrator when reachable. After deciding who should own publication, the incoming clone runs `node scripts/main-integration-window.mjs publication claim <inspected-marker-sha>`. A stale SHA requires fresh inspection. Ownership has no wall-clock expiry, so an offline host keeps its recorded identity until this explicit comparison replaces it. The prior clone's pending publication fails even if its proposed main commit would fast-forward.

Keep using `scripts/push.sh` with the selected strategy. It reserves the local writer and keeps the existing exact-tree gates, staging policy, and exact green promotion checks. Each managed code update advances the expected `refs/hotsheet/integration-owner` commit in the same atomic push. Main remains fast-forward-only. Managed promotion also requires that origin's integration branch still holds the exact green SHA. If Git cannot confirm the marker and code ref, inspect their current state before retrying or recording a ticket phase. Never fall back to a plain push. A remote that hides the marker or lacks atomic push support cannot publish in this mode.

Edits, commits, verification, and local handoff preparation are available offline. Parking a reviewed handoff on `merge-pending/*` remains available when the remote is reachable. The managed hook refuses direct writes to the protected refs before applying any normal exemption. Registry-only auto-publication therefore leaves the commit local and reports the hook failure. The designated owner can publish it through the managed wrapper. Changes to ordinary working branches retain their existing hook checks.

This fence is cooperative. Keep all participating clones on compatible hooks, and use server-side branch protection where available for unmanaged writers. A Git transaction cannot also write an independent coordination ledger or ticket store. After a lost connection or owner transfer, reconcile current refs, exact covering CI and prior ticket updates before recording a batch or completing tickets. The ticket-store completion reservation below (HS2-7J9J01) fences the ticket side of that boundary.

Managed publication, supervised handover and serial completion require a full Git history without local graft metadata (HS2-556ABR). Linked worktrees share this requirement through their common Git directory. Use a complete reviewed checkout for these operations if the existing checkout has a shallow boundary or graft file. Ordinary unmanaged Git operations retain their existing repository rules.

### Ticket-store completion reservation (HS2-7J9J01)

The Git ticket-store authority separates admission from the terminal write. It
admits an exact live Git-ref claim, a direct terminal commit of the named ticket,
and an exact publication identifier. Admission writes an immutable reservation
and advances the ticket owner and claim markers in one atomic Git push. A
reserved completion can finish after the claim's lease expires. The legacy
expiry sweep preserves the reserved marker. Renewal of the same claim attempt
keeps the reservation and a replacement claim fences it.

For an opted-in store, ordinary lifecycle actions cannot move an open ticket
into Archive, Trash or a moved tombstone. Restoring a legacy Trash ticket to
an open status remains available. A restore into Completed or Verified
requires canonical completion. Identity-preserving moves require both Git
stores to support ordinary lifecycle changes. A provider Move refuses a
managed source before creating a destination ticket. Explicit Copy still
creates a fresh open ticket with source provenance (HS2-MRCXPX).

Managed headless edits commit locally and leave publication to sync. Sync
reviews every outgoing commit before replaying diverged work and again
before pushing. Review uses the same complete-history check as managed
publication and refuses graft or shallow metadata in the common Git directory,
including an existing entry that Git cannot resolve.
It refuses unauthorized terminal transitions, hard removals
and changes to the established managed store identity or policy. It keeps
refused local commits available for recovery. A clean clone can pull the
canonical ticket change and recover its receipt from the remote. Ordinary
approved edits can publish as an exact fast-forward of the tracked origin branch. Initial
managed setup needs an established canonical branch. Sync uses the configured
origin branch when its local tracking ref has a different name. An unfinished
managed merge or rebase stays paused for review. Raw Git and writable older
clients remain subject to the receiver policy for rollout.

An incoming owner first prepares a pending ticket epoch to fence the previous
owner. The integration caller verifies the code-owner transfer before activating
that epoch. Finalization compares and advances the current epoch and canonical
ticket branch, records an immutable receipt, and consumes the exact claim marker
in one atomic push. An unrelated branch change leaves the ticket untouched. The
owner can abandon the exact reservation and prepare another from the current
branch. After an interrupted acknowledgement, inspect the receipt against the
canonical branch before retrying or updating any local integration records.
Repositories without atomic push support leave shared completion unavailable.

#### Batch member admission (HS2-QPHVC6)

A batch member hands off long before its shipping commit exists, and the owner
holds one reservation at a time. So the worker records a pending admission while
its exact claim is still live. One atomic push keys the claim marker with the
operation and creates `refs/hotsheet/completion-admissions/<operation>`. The
admission binds no ticket-branch base, completed ticket commit or publication,
and leaves the owner and canonical branch untouched, so every member of a batch
can hold one. The keyed claim survives the worker's release and the expiry
sweep. A replacement claim still fences it.

When the batch is green, or a staged batch is promoted, the owner finalizes each
member in turn through the same reservation and terminal transaction. The
admitted claim identity stands in for the expired lease. Each member's
completed ticket commit is prepared on the current canonical branch, so a
member prepared before another member's completion is rebuilt on the new
branch tip. One operation keeps one reservation and one receipt. A retry
returns the receipt, and an interrupted finalization finishes the recorded
reservation rather than a newly prepared candidate. An owner that moved hosts
finalizes under its new epoch and fences the old one. A red or aborted batch
abandons the admission. The same push removes the operation key from a
surviving admitted claim, and the canonical branch is never touched. Once a
reservation or receipt exists, only the serial abandonment or the receipt
decides the operation. A live serial reservation cannot take an admitted
operation or a claim keyed to another member's pending admission.

**Across hosts (HS2-N0JAES).** The paired owner identity stays with the host
whose code checkout holds it, so the owner cannot move while a member is
reserved. Another host's handover is refused as busy, and that host cannot
finish the reservation itself, until the reserving host finishes or abandons
it. A finalization interrupted by an unreachable code or ticket remote leaves
at most its reservation. A later retry finishes that reservation without
reading CI again, and no step pushes code. Any host that can read the ticket
remote then replays the same receipt. A staged member whose promotion was
denied never reached `main`, so its finalization is refused and its admission
waits for the batch that takes it again. Replay over a ledger copied to
another host attributes the completion to that later batch and reports the
aborted, re-staged or invalidated entry as superseded. Wiring `check_staging_tip` and
finalization into promotion is HS2-133KP1.

**Rebuilding on a fresh clone (HS2-Z24GMK).** The maintainer chose to carry the
ledger. Neither remote records batch ids, batch state or the member-to-shipping-commit
map, so the integrator copies the old host's `batches.json` to the new clone and runs
`coordination batch-replay --ledger <file>` (docs/05-ai-tool-plugins.md, Moving hosts).
The replay verifies each member's operation against its receipt on the ticket remote:
the receipt, its reservation, the completed ticket commit on the canonical branch, and
the retained publication evidence for this operation, ticket and store instance. A
verified receipt completes the member, with its code head among the member's shipping
commits, once the batch is green or promoted. Replay then installs the ledger and moves
a member this pool holds from `ci` to `done`. A member without a receipt stays owed;
finishing it still needs the owner host's `managed-complete --admitted`. A tampered,
incomplete, unconfirmed or missing receipt refuses the whole replay with a typed error,
and nothing changes. The result is the same whatever order the carried file lists
batches or members in. Replay reads only: it never pushes code, writes a receipt or
touches a ticket, so a repeat, or a replay on the old host, changes nothing more. It
does not help when the old host and its ledger are lost; rebuilding from the remotes
alone would need a durable ledger record, which the beta lock leaves out
(HS2-WJMS0G).

**When a member leaves batch integration (HS2-K3D6CP).** Only a review return
gives up a member's admission. The returned handoff stays fenced, and its
correction is a new assignment with a new claim and operation. That includes a
suspect held at a re-stage, which leaves through a review return. Every other
batch transition keeps the admission:

- an abort, a re-stage, an invalidation or a released hold returns members to
  handoff, and they re-batch with the same operation (the worker's claim is
  already released, so it could not admit again);
- a red unstaged batch's code is already on `main`, and the publication verifier
  accepts any green covering run whose head contains the publication, so the
  member still finalizes after the fix forward;
- `coordination recover` takes only interrupted Offered or Accepted
  reservations, which carry no handoff.

`coordination review-return` (`--ticket-branch` defaults to `refs/heads/main`), and
the pr-review return inside `pr-sync`, record the durable return first. They then
retire the returned handoff's admission through the registered checkout and report
`{assignment, completion_operation, admission: abandoned|absent}`. A refused return
never touches the admission. If the process stops between the two halves, replaying
the same `review-return` with the same evidence note repairs the pair: the return
replays without a change, and the abandonment reports `absent` once nothing is left
to retire. A reservation or receipt still refuses abandonment.

Worker and integrator wiring (HS2-H1CBM8):

- **Worker.** While the claim is still live, the worker runs
  `hotsheet-cli managed-admission --ticket @project/connection:ULID --ticket-branch refs/heads/main --operation <ulid> admit --worker <id> --claim-attempt <ulid>`.
  The serial adapter requires the registered Git source, the canonical ticket
  Started and claimed by that worker on that exact attempt, and the live Git-ref
  claim. The worker then releases the claim; the release keeps a marker keyed to an
  admission, while a deliberate release still fences a serial reservation
  (HS2-2949EJ). It records the handoff with
  `coordination worker --phase handoff --commit <sha> --completion-operation <ulid>`
  (`--ticket-branch` defaults to `refs/heads/main`). Before writing the pool, the
  command reads the remote admission and requires this ticket and the worker's
  exact claim attempt. The pool carries the operation only at schema ten
  (docs/05-ai-tool-plugins.md §5.9.1). `managed-admission ... show` reports the
  admission. `abandon` is the strict manual form; a review return now abandons
  automatically (HS2-K3D6CP, above).
- **Integrator.** `batch-open` copies each member's operation into the ledger.
  `hotsheet-cli managed-complete --admitted` finalizes an admitted member with its
  verified publication. The admitted claim attempt replaces the released lease and
  canonical holder. The candidate is prepared on the current canonical branch, the
  reservation names the admission as its fourth parent, and a paired owner passes
  its Ready observation. A replay returns the receipt without reading CI, and the
  live-claim operator refuses an admitted operation. An aborted batch keeps its
  members' admissions, because they return to handoff for a later batch.
- **Not yet wired.** The publication verifier binds one completion intent per
  code-owner marker, so only one member of a multi-member batch push can produce
  verified evidence today. Automatic finalization at batch green or promotion waits
  on a batch publication binding (HS2-133KP1). A host the integrator moved to
  rebuilds its batch state with `coordination batch-replay --ledger` (HS2-Z24GMK,
  above).

The serial managed writer can prepare publication evidence with
`scripts/push.sh --completion-intent <reviewed-file>` and the normal exact
`--gate-arg --ticket --gate-arg <connection>:<native-id>` selection (HS2-RZ7DB9).
The reviewed JSON uses `version: 1`, a stable ULID `operation`, exact
`@project/connection:native-id` `ticket`, `storeInstance`, full `ticketBranch`,
stable provider `codeRepository` identity, exact `codeHead`, and the reviewed
`source` commit SHAs. The registered checkout must confirm the Git store
instance, and the canonical branch on the store's `origin` must opt into
`cooperativeGit`. The usual managed code owner, local reservation and selected
gate apply. The wrapper creates the immutable ticket intent first and includes
its exact Git object ID in the atomic code and publication-owner push.
Managed checks use the advertised objects and their original ancestry even if
the local checkout has replacement refs.

If that code push is rejected, the intent is available for an identical retry.
A different binding or code head cannot reuse the operation. If code main
already contains the reserved HEAD, inspect its existing publication before
retrying. The intent alone grants no permission to finish a ticket. Activation
still requires the trusted serial finalizer, verification of covering CI, and
the current ticket-side claim.
The first admission requires fresh verified CI and the exact live claim. An
already admitted operation can finish with the retained proof when CI becomes
unavailable or the same claim expires (HS2-RZ7DB9). Recovery matches the
selected code marker and run attempt, original worker claim attempt, owner
epoch and ticket branch. Finalization still compares the admitted owner,
branch and current claim and confirms the exact receipt. A reopened ticket
exposes the earlier completion as a historical receipt.
The native read verifier resolves a registered GitHub.com origin, verifies
the exact code-owner ancestry, and reads the immutable intent through the
effective Git-ref claim repository and remote (HS2-YDF0P6). It checks the
provider's numeric repository identity, workflow, push event, branch, exact run
and attempt, and green coverage. The native `hotsheet-cli managed-complete`
operator requires an explicit actor role and an exact
`@project/connection:ULID` ticket. Its arguments identify the canonical
ticket branch, immutable publication operation and code marker, owner epoch,
repository ID, CI run and attempt, and original worker and claim attempt.
For fresh admission, `--github-connection` selects the checkout's enabled,
reviewed GitHub.com source for the code repository. The native request uses
the fixed GitHub.com API, disables redirects, and applies the shared HTTP
bounds. A saved credential with a different recorded or bundled web origin
is refused before refresh or API access. Omit the credential selector to
recover an admitted operation or read its confirmed receipt. The operator
reports the current or historical receipt and its publication as JSON. It
still requires a proven association
between the local code owner and ticket epoch before a terminal mutation.
Fresh admission also requires the verifier's non-serializable publication
proof and checks its observed canonical main tip before preparing the
terminal change. An admitted reservation keeps its existing durable proof.
An owner transfer candidate can bind the existing clone identity to the
exact guarded acquisition marker and predecessor (HS2-P0G8XN). Its fresh
acquisition generation maps bit for bit to the ticket epoch's ULID format.
This keeps repeated acquisitions by one clone distinct. The local candidate
alone grants no authority. The pending ticket epoch must retain the association,
then verify the paired code transfer before the epoch can become active.
The local preparation helper retains one acquisition object per operation.
An identical retry recovers the original OID and predecessor from either
linked worktree. A different predecessor is refused. The local retention ref
does not travel to the remote. A supervised writer can propose the retained
object ID under the existing guarded predecessor comparison.
The native inspector independently reads that local Git object, verifies the
clone owner and predecessor, derives the same epoch and confirms the exact
owner ref on the reviewed code origin. This separates code observation from
the decision to activate the pending ticket epoch. The ticket-side comparison
can retain a version 2 Pending association with the reviewed GitHub.com
repository ID and route, code branch, preparation operation, and exact
acquisition and predecessor. It can recover the observation after losing local
Git data once the code acquisition is on the reviewed origin. An identical
preparation retry keeps the original ticket marker.

Version 1 owner and receipt records retain their original format. Older readers
refuse a paired version 2 owner. The legacy owner commands refuse to replace or
activate it, and legacy terminal reservation remains fenced even after paired
activation. The compiled recovery proof binds the selected code and ticket
repositories and the exact Pending ref. After rechecking the reviewed code
owner, it compares that Pending ref and records Ready with the same pairing.

The code owner can move after that final code read and before the independent
ticket CAS completes. The ticket CAS alone cannot observe that movement.
Rollout requires a trusted writer that fences the ticket epoch before each code
transfer. Recovery of an unpushed acquisition after loss of all local copies
also remains open.

Ready authority can be inspected without an owner ID supplied by the caller.
The native reader matches the clone's local owner to the current ticket pairing.
An ordinary guarded code update carries the acquisition OID in its version 1
publication marker (HS2-ZGW4XK). The hook checks the pointer against the exact
previous owner marker in the paired ref update. A new acquisition, including
reacquisition by the same clone, has a new OID and invalidates the previous
pairing. A changed observation requires a new read.

A prepared successor to a paired Ready epoch must use the exact current code
marker as its predecessor, including any later code publication. The ticket
authority checks the recorded acquisition against canonical code history and
compares the same reviewed repository identity and branch before replacing
the exact Ready marker with Pending. A Reserved epoch must settle its admitted
operation or deliberately abandon it before another owner can prepare a
successor. The new clone can prepare locally while offline. The compiled ticket
transition and code transfer still require the two remotes.

For an existing paired owner, use `node scripts/main-integration-window.mjs
publication prepare <operation-ULID> <code-owner-marker>` to retain the exact
local acquisition. Use `hotsheet-cli managed-handover --actor-role human
--ticket <qualified-ticket> --ticket-branch <full-ticket-ref> --operation
<operation-ULID> --repository-id <reviewed-GitHub-ID> prepare --ready
<ticket-owner-marker>` to fence the existing epoch. The ticket-side owner
marker is the observed `refs/hotsheet/completion-owner` of the reviewed
ticket origin. Repeat the command with `finish --pending <returned-marker>`
to transfer the prepared code ref through the installed guard and activate
the exact Pending epoch. Retry the same finish operation after an unavailable
ticket remote or an interrupted acknowledgement. Once code origin holds the
acquisition, finish can recover using the durable Pending marker without
the local anchor. A confirmed Ready successor can also be returned again.
Production rollout requires receiver or writer permissions that limit owner
transfers to this supervised path.

**Checkout lost before the code CAS (HS2-09V69C).** The acquisition commit
exists only in the issuer's clone until the guarded code update publishes it.
If every copy of that clone is lost first, the Pending fence is terminal for
now: no command publishes or abandons it. Finish and recovery from any other
clone report _the paired acquisition was never published_ while code origin
still names the acquisition's predecessor, and report the conflicting-owner
evidence error when code origin names some other owner. Neither activates the
Pending epoch or changes the ticket or its claim. Operator steps:

1. Run the same `finish --pending <marker>` from a surviving clone, if any. A
   clone that still holds the acquisition completes the handover normally.
2. Otherwise leave the Pending marker in place. Do not move
   `refs/hotsheet/integration-owner` on code origin or the ticket owner ref by
   hand, and do not start another handover for that ticket branch.
3. Record the operation id, the Pending marker and the code owner ref value on
   the affected ticket and raise it with the maintainer.

Retaining the acquisition before Pending, and a remote-enforced abandonment,
wait on a commissioned protected receiving remote (HS2-K4NXF9, live part
HS2-HG13F8); the maintainer chose to keep the fence terminal until then.

### First paired owner (HS2-12BEFV)

The supervised first adoption is available only when the reviewed ticket origin
has no completion owner or prior reservation or receipt refs, and the reviewed
code origin already holds the exact acquisition retained by the local clone.
A later code publication or a legacy owner requires a separate reviewed path.
Use the registered canonical Git ticket, an authenticated public GitHub.com
connection for the code repository and the independently reviewed ticket-origin
fingerprint. The ticket clone must be on the branch that tracks the origin's own
HEAD. The fingerprint is the lowercase SHA-256 of the single effective fetch
and push URL, excluding the trailing newline. Record it during review and reuse
that value for every retry. The first-owner reads and CAS use the same frozen
remote settings. A change to the live ticket origin requires a new review.

```sh
hotsheet-cli managed-handover --actor-role human \
  --ticket <qualified-ticket> --ticket-branch <full-ticket-ref> \
  --operation <existing-acquisition-operation> --repository-id <reviewed-GitHub-ID> \
  adopt-first --github-connection <reviewed-GitHub-source> \
  --ticket-origin-fingerprint <reviewed-ticket-origin-sha256>
```

The operator compares the authenticated repository ID and publishes only the
ticket owner ref. It creates a sealed Pending marker from confirmed absence,
then compares that exact marker to record Ready. The code and ticket origins
are rechecked before activation and before reporting Ready. The same operation
can recover a lost Pending or Ready acknowledgement, or a lost local acquisition
anchor after Pending, if the matching local clone owner and the exact code
acquisition still exist. A missing initial anchor cannot establish an operation.
Older readers refuse the sealed pairing. Once the first epoch is Ready, ordinary
successor handover follows the existing paired authority rules. The two origin
comparisons remain cooperative and independent. Live commissioning requires
a protected receiving remote verified by `managed-commission` (HS2-K4NXF9;
live remotes in HS2-HG13F8). Pre-publication object loss
keeps the Pending fence terminal, as described for successor handover above
(HS2-09V69C).

The native paired continuation (HS2-6S70BY) keeps the version 2 code association
through Ready, Reserved and Ready again. Admission checks the locally held
acquisition and verified publication before reserving the live claim. A
restarted caller can finish the exact admitted operation after lease expiry
using its retained CI proof. It must still hold the matching acquisition and
confirm the same reservation, canonical ticket branch, and admitted claim
attempt. A replacement acquisition or claim refuses finalization. Deliberate
abandonment preserves the association and any surviving claim without moving
the ticket branch. Legacy terminal mutation cannot advance a paired owner.

The reader still accepts earlier version 1 markers without the pointer. To
adopt a legacy history, the writer verifies the acquisition within a bounded
linear walk. It refuses to write when the legacy acquisition is beyond the
bound. With successive guarded pointers, a current reader checks their agreement
and verifies the exact retained acquisition object and ancestry without parsing
each intervening marker. This continuity relies on all writers using the paired
guard. The trusted remote writer and rollout remain separate requirements.
Staged and batch projection recovery is tracked in HS2-Q0SN8S. Offline local
editing, verification, and handoff preparation remain available.

### Commissioning on protected receiving remotes (HS2-K4NXF9)

The managed authority stays inactive until both receiving remotes refuse the
authority refs and canonical branches to unmanaged writers. Without that
protection, a client without the cooperative hooks could move them around the
fence. `hotsheet-cli managed-commission` is the idempotent headless path that
checks the protection and then turns managed mode on. Run it from any directory,
with `-C` naming the ticket store and `--project` the code clone:

```sh
hotsheet-cli -C <ticket-store> managed-commission --project <code-clone> check
hotsheet-cli -C <ticket-store> managed-commission --project <code-clone> check --probe
hotsheet-cli -C <ticket-store> --actor-role human \
  managed-commission --project <code-clone> enable
```

`check` reports each check as JSON and exits non-zero until all of them pass.
Every check that does not pass carries an exact next step, and `next_steps`
numbers them once in check order. The readiness checks are read-only:

- both clones have complete history (HS2-556ABR);
- each origin has one matching fetch and push URL;
- the code clone runs the tracked `.githooks/pre-push` guard;
- the canonical ticket branch (`--ticket-branch`, default `refs/heads/main`)
  exists on the ticket remote;
- both receivers advertise atomic push, which a dry run confirms without
  sending anything.

Protection stays _unverified_ until `--probe` runs. Each probe is the atomic
push an unmanaged client would send. It skips local hooks and updates the
protected ref `R` (a fast-forward when `R` is a commit). In the same push it
creates `R/hotsheet-commission-probe`. The two names conflict as a file and a
directory, so a receiver without a policy fails the whole atomic transaction and
writes nothing. A protecting receiver refuses `R` with its own reason first.
Only that policy refusal verifies `R`. Git's transaction and lock failures,
client-side refusals and an unreadable report stay unverified. A probe the
receiver accepted fails, with the exact restore step for the trusted writer.
The probed refs are:

| Remote | Refs                                                                                                                                                                                     |
| ------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Code   | `refs/hotsheet/integration-owner`, `refs/heads/main`, and `refs/heads/integration` when present                                                                                          |
| Ticket | `refs/hotsheet/completion-owner`, a fresh name in each of `refs/hotsheet/claims/`, `completion-reservations/`, `completion-receipts/` and `completion-admissions/`, the canonical branch |

The probe uses the remote's own URL unless `--code-probe-url` or
`--ticket-probe-url` names a URL that authenticates as a separate unmanaged
role. This matters when the receiver tells roles apart by credential rather
than by the ref set an operation sends.

`enable` always probes. Only when every check passes does it set the code
clone's local `hotsheet.managedPublication` and write `managedCompletion:
"cooperativeGit"` to the store's `hotsheet-store.json`. The store change is
committed locally for the next `hotsheet-cli sync` to publish. A report that is
not ready changes nothing, and a rerun after success reports `changed: false`.
`enable` requires `--actor-role human`, because commissioning a live remote is a
maintainer decision.

**Trusted writer model by provider.** Hot Sheet does not configure provider
protection itself. The command verifies the result whichever model the
provider uses:

- **Self-hosted Git receiver.** A `pre-receive` policy admits only the exact
  ref sets the cooperative operations send and refuses everything else. This
  is the shape of the HS2-M3MK0J and HS2-K4NXF9 fixtures.
- **GitHub or GitLab.** Rulesets and protected branches can restrict the
  canonical branches to the trusted writer. They do not cover custom
  namespaces such as `refs/hotsheet/*`. A probe through a writable
  credential therefore stays unverified for those refs. Either give unmanaged
  roles read-only access, with the trusted writer as the only account allowed
  to push, or put a receiving service in front of the remote that applies the
  self-hosted policy.

The disposable-receiver tests cover open, partially protecting, fully
protecting, non-atomic and unreachable receivers. Configuring and probing the
provider live test repositories and this project's own remotes needs maintainer
approval. HS2-HG13F8 tracks that work, together with the final writer-model
choice per provider.

## Selection and precedence

The supported policy writers validate development and integration against one
shared settings snapshot before saving either key (HS2-K155DM). The headless
allow, withdraw and default commands edit the current policy within that same
transaction. The shared `settings set` path for these two keys uses the same
validation. An absent development policy still keeps legacy integration and
verification behavior. The CLI and API use the same linked legacy settings for
a registered checkout before its first canonical settings write. The
transaction covers upgraded cooperating processes using the same checkout and
machine settings-lock home. Git writes and imports continue through their
existing recovery paths.

The development strategy policy accepts `version: 1` and `version: 2`. Both versions contain `default`, optional `green_main_goal_minutes` (1–10,080; default 360), and optional `best_effort_budget_minutes` (1–1,440; default 10, used only by CI First). `default` is one of the four built-in names above. A version 2 policy may also contain a map of up to 20 named custom strategies and `default_custom`. An explicit ticket instruction takes precedence over an explicit session instruction, which takes precedence over the project default. The local gate recognizes `development-strategy:<name>` on a ticket (ticket tag autocomplete offers that tag for each built-in and each of the project's custom strategies, HS2-PN74AH) and `HOTSHEET_DEVELOPMENT_STRATEGY=<name>` for the session. `coordination development-strategy-resolve --session <name> --ticket <name>` previews the same precedence in the headless CLI. The selected integration strategy must already be allowed by the project's existing `integration_strategies` policy: `serial` is always allowed; staged and batch strategies require a reviewed `coordination strategy-allow --strategy <name> --reason <why>` first. A conflict fails explicitly and does not rewrite either policy.

Read the policy with `hotsheet-cli coordination --project <checkout> development-strategies`, or `GET /checkouts/{reference}/development-strategy`. The GET route also accepts optional `session` and `ticket` named-strategy query parameters to preview the effective selection and its `source` without changing the saved policy; ticket takes precedence. An unknown name is refused. Set it with `hotsheet-cli coordination --project <checkout> development-strategy-set --preset <name> [--green-main-goal-minutes <minutes>] [--best-effort-budget-minutes <minutes>]`, or authenticated `PUT /checkouts/{reference}/development-strategy` with the versioned policy object. Both paths use the same Rust validation and shared settings write. A new integrator can select a session override with `register --development-strategy <name>` (or `next` with the same option). A separate `--strategy` must agree with that preset. When it does not, the refusal names the resolved development strategy and its integration mode, plus each `--development-strategy` value that integrates with the requested mode (HS2-0H90R3); a currently registered generation keeps its recorded integration strategy. The REST route is owner-authenticated by the server's usual checkout boundary. The GUI editor (HS2-NBDXPW) calls this route, shows a Saved policy summary of the project's resolved policy, and shows the live source-scoped cadence from the Workers stream. It has no session/ticket override preview (HS2-MN0MXT). When the selected strategy's integration mode is not allowed yet, the editor says so before saving, requires a reason, and asks for confirmation; it then allows the mode through `PUT /checkouts/{reference}/integration-strategies` (the `strategy-allow` workflow, default unchanged) before saving the strategy, and never allows a mode silently (HS2-N0KNHK).

Example shared value:

```json
{
  "development_strategy": {
    "version": 1,
    "default": "steady-main",
    "green_main_goal_minutes": 360
  }
}
```

The headless update rejects unsupported versions, unknown names, invalid green-main goals, and a staged preset when `ci-staged` is not permitted. The underlying integration-policy allowlist remains the authority for whether a new integrator may register on `ci-staged`. Changing a default never mutates a live coordinator session or retrospectively completes a ticket. Cadence automation (HS2-0BJ1A3), skill setup (HS2-F9062F), and GUI selection (HS2-NBDXPW) share this policy. No customer content is stored in it.

## Named custom strategies (HS2-ARJNJV)

Version 2 adds a validated `custom` map and an optional `default_custom` selector. A custom name is lower-case kebab-case and cannot collide with a built-in name. A custom strategy cannot select the `best-effort` local gate, which belongs to CI First alone. CLI `development-custom-set --name <name> --file <json> [--select-default]` validates and stores one definition; `development-custom-select --name <name>` selects an existing definition. `development-strategy-set --preset <built-in>` clears `default_custom` for a safe rollback, retaining the custom definitions. Session and ticket overrides use the same names. `development-strategies` and the authenticated REST report include the effective name, source, and resolved custom fields. Version 1 projects keep their existing integration default and risk-tier local checks until explicitly changed.

The only connected CI gate supported by this checkout is `CI`; an unrecognized check name fails validation. A custom policy requires the project's checked-in `.github/workflows/ci.yml` named `CI` and a configured `origin` remote. Every writer (the named `development-custom-set` and `development-custom-select` commands, the REST replacement and the generic shared `settings set development_strategy`) applies one rule against the stored policy: adding or changing any custom definition, active or not, or selecting a custom project default other than the stored one, requires both. Removing customs, returning to a built-in, and re-saving unchanged pre-existing definitions do not, so a rollback or repair works after the checkout loses its workflow or remote (HS2-WK6MY7). Read-only ticket and session resolution still resolves a stored custom; integrator registration checks the capabilities when it selects one. `ci-staged` requires an allowed strategy and its exact configured staging branch; that scratch branch need not exist before the integrator creates it. `batch` likewise requires an allowed strategy. Red CI still needs attribution before completion. Serial and pr-review (HS2-SHA5NM) policies require `attribute-and-retry`; batch and ci-staged require `fallback-to-serial`, matching their existing circuit breaker. Unsupported combinations are refused. Cadence automation for that recovery is HS2-0BJ1A3. `test_plan_timing` declares whether the plan is required before work or before handoff; HS2-F9062F owns installing that instruction into agent workflows. The green-main goal is a target, never permission to promote a red SHA. Custom checks can raise a ticket's minimum tier, select browser/platform/performance coverage, and cap T0/T1 planning time; T2 and full-local checks cannot have a time budget. Required affected checks always run. An AI agent can add a registered affected check with `scripts/check.sh --propose-stage '<cwd>::<command>'`; the gate rejects unknown or unaffected commands and includes the proposal in the exact receipt. A proposal cannot remove mandatory checks.

Strict serial example:

```json
{
  "version": 2,
  "default": "ticket-assured",
  "default_custom": "strict-review",
  "custom": {
    "strict-review": {
      "integration": "serial",
      "local_gate": "full-local",
      "minimum_tier": "T2",
      "browser": true,
      "platform": true,
      "perf": false,
      "test_plan_timing": "before-work",
      "ci_gate": "CI",
      "red_ci_recovery": "attribute-and-retry"
    }
  }
}
```

Fast reviewed batch example (requires `batch` in `integration_strategies.allowed`):

```json
{
  "version": 2,
  "default": "ticket-assured",
  "default_custom": "fast-reviewed",
  "custom": {
    "fast-reviewed": {
      "integration": "batch",
      "local_gate": "risk-selected",
      "minimum_tier": "T1",
      "budget_minutes": 5,
      "browser": false,
      "platform": false,
      "perf": false,
      "test_plan_timing": "before-handoff",
      "ci_gate": "CI",
      "green_main_goal_minutes": 180,
      "red_ci_recovery": "fallback-to-serial"
    }
  }
}
```

## PR-review integration (HS2-SHA5NM)

`pr-review` is an integration strategy for projects whose `main` is protected by
required reviews: every ticket reaches `main` through its own GitHub pull request,
merged by GitHub after approval and CI. The integrator still reviews each handoff,
but it never pushes `main`; `scripts/push.sh` refuses a live pr-review integrator and
names `coordination pr-open` and `coordination pr-merge`. Allow it with `coordination
strategy-allow --strategy pr-review --reason <why>` and record the deviation beside the
push policy. A named custom strategy may select it with `ci_gate: "CI"` and
`red_ci_recovery: "attribute-and-retry"`; it takes no staging branch, circuit breaker
or release train. Local gates stay as the effective strategy selects: the worker's
handoff gate is the pull request's gate evidence, and the covering `main` CI run of the
merge commit is the completion gate as for a serial push.

The flow is `pr-open` (push `review/<SLUG>`, open the pull request, enter integration),
a webhook-driven `pr-sync` (requested changes or a closed pull request review-return the
handoff for an ordinary correction; a merge enters CI), and `pr-merge` (only approved
and GitHub `mergeable_state` `clean`, never bypassing protection, default method
`merge`). The integrator then records the integration of the printed merge commit with
`scripts/integration-record.mjs` and completes after green covering CI. Details,
the ledger and the wake path are in
[05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.9.1 "PR-review integration".
