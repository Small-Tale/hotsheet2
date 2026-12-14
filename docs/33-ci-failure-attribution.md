# CI failure attribution (HS2-HAHX20)

When a batch of integrated tickets shares one CI run and that run fails, `scripts/ci-failure-attribution.mjs` files one follow-up bug per distinct failure and points it back to the most likely source tickets. The attribution is best effort: each suspect carries a stated confidence and the reason for it, and a person or the integrator confirms the cause before acting. Batch integration mode (HS2-9G0M3V) and CI-staged mode (HS2-GT57BQ) call it after a red run; people can run the same command. It does not choose an integration strategy, change coordination state, push, or complete tickets.

## Run it

```sh
# From GitHub: reads every attempt of the run with gh.
node scripts/ci-failure-attribution.mjs --manifest <batch.json> --store <ticket-store> --run <run-id> [--project <checkout>]

# From saved output: the latest attempt's failed log, earlier attempts, and uploaded reports.
node scripts/ci-failure-attribution.mjs --manifest <batch.json> --store <ticket-store> --run-id <run-id> \
  --log <failed.log> [--earlier-log <attempt-1.log>]... [--report <junit.xml|vitest.json|playwright.json>]...

# Rank with per-test coverage where it exists (HS2-73RY95); repeatable.
node scripts/ci-failure-attribution.mjs ... --coverage <per-test.lcov>
# (--run also reads the run's failing-test-coverage-lcov artifact, HS2-WJFE7P.)

# Print the proposed follow-ups without writing anything.
node scripts/ci-failure-attribution.mjs ... --dry-run
```

`--project` is the checkout at the batch's shipping commit (default: the current directory). `--cli <path>` (or `HOTSHEET_CLI`) chooses the `hotsheet-cli` binary, and `--actor-role`/`--actor-id` are passed through to every ticket write. The command prints one JSON document: the batch id, the run, every proposal with its suspects and reasoning, and, unless `--dry-run`, what was filed. Exit 0 means the attribution ran, whether or not it found failures. Exit 1 means invalid input, a run that has not completed, or a failed `gh`, Git or `hotsheet-cli` call.

The entry point is a root `scripts/*.mjs` command, like `ci-gate.mjs`, `ci-completion-proposal.mjs` and `integration-record.mjs`. It composes `gh`, Git and `hotsheet-cli` the same way, so no new Rust subcommand is needed for headless parity. The pure core (`attribute({ manifest, parsed, run, repo, coverage })`) and the filer (`fileAll`) are exported for batch mode to call in-process.

## Batch manifest

Batch mode writes the manifest. Version 1:

```json
{
  "version": 1,
  "batch_id": "batch-0001",
  "project_id": "<checkout-id>",
  "shipping_sha": "<batch main SHA, optional>",
  "tickets": [
    {
      "slug": "HS2-ABC123",
      "ticket": { "project_id": "<checkout-id>", "connection_id": "<connection>", "native_id": "<native id>" },
      "source_commits": ["<full sha>"],
      "shipping_commits": ["<full sha>"],
      "changed_files": ["optional/list/of/paths"]
    }
  ]
}
```

Tickets are routed by their qualified `(connection_id, native_id)`; the slug is only for display. Without `changed_files`, the files come from `git diff-tree` of each shipping commit in `--project`. The manifest order is the batch order, and it breaks ranking ties.

## CI First attribution (HS2-H21PJS)

For a completed red full `CI` run on `main`, use the range command from the
registered project. It reads the project's CI First policy and the selected
linked Git ticket store. Fetch `origin/main` when the local checkout needs the
red run's history.

```sh
node scripts/ci-first-attribution.mjs --run <red-run-id> \
  --project <checkout> --store <linked-store> --dry-run

node scripts/ci-first-attribution.mjs --run <red-run-id> \
  --project <checkout> --store <linked-store> --report-to <ticket-slug>
```

The command chooses the nearest successful full `CI` revision on the red
commit's first-parent history from recent successful main runs. For older
history, give `--green-run <run-id>` to validate a designated earlier green
run. Slug-first subjects group multiple shipping commits under each qualified
ticket. The JSON lists skipped commits, including unowned subjects and ticket
slugs absent from the selected store. An applying run requires every slug-first
commit in the range to resolve to a ticket. A successful full run at the same
source leaves an empty attribution range.

The existing attribution rules rank the results using a disposable detached
checkout at the red revision and the run's test evidence. An applying run
uses the existing idempotent follow-up writer and
adds one summary note for the red attempt on the nominated ticket. A changed
run attempt requires a fresh review. The JSON includes the manifest, range,
skipped commits, ranked proposals, and filing results when applied. Use
`--actor-role` and `--actor-id` to identify the note author and `--cli` to
select a particular Hot Sheet CLI binary.

## On-demand bisect (HS2-9PHHHS)

Choose a specific attributed test that still needs a cause, then invoke
`hotsheet-ci-bisect`. Give the same version-1 manifest to the headless command.
Bisect needs `shipping_sha`, each ticket's shipping commits, and the locally
available predecessor. The shipping commits must be consecutive and merge-free.

```sh
node scripts/ci-bisect.mjs --manifest <batch.json> --project <checkout> \
  --check 'node-test:scripts/example.test.mjs > the failing case'
```

Use the failure identity as published in the attribution follow-up. The
supported identities are `nextest:<binary> <test path>`,
`node-test:<file> > <test name>`, `vitest:<file> > <test name>`, and
`playwright:<file> › <suite and test title>`. For a package runner, supply
`--cwd <package path>`. If the CI report names an absolute or project-relative
path, give its package-relative suffix with `--file <path>` while preserving
the original identity. For Playwright, select the observed `--engine`.

The command tests the predecessor and the shipping tip before bisecting. Each
probe requests one attempt of the selected case in a disposable detached clone
with its own build outputs. Package runners install dependencies from the
selected revision's lockfile using `npm ci`. The final result identifies the
failing commit, its passing predecessor, and the owning ticket. Bisection
assumes a stable transition from passing to failing over the batch. A missing
case, build failure, incomplete report, or retry-assisted result is
inconclusive. Use `--timeout-ms` to change the runner and setup command limit.
Exit statuses are 0 for a located boundary, 2 for an inconclusive result, 1
for invalid inputs or operation errors, and 130 for cancellation by signal.

Add `--follow-up <slug> --store <ticket-store> --run-id <CI run>` to record the
finding. The script verifies the follow-up's batch and attribution marker, then
appends one note for that finding. The note names the observed lead suspect and
preserves the original ranking as historical evidence. Existing integration
and CI scheduling continue to use their configured strategy.

## Failures

`scripts/ci-failure-parse.mjs` reads the output of `gh run view <run> --attempt <n> --log-failed` (lines of job, step, timestamp and text) and test reports:

| Source                                           | Failure identity                               |
| ------------------------------------------------ | ---------------------------------------------- |
| cargo-nextest (`FAIL`, `TIMEOUT`, signals)       | binary id and test path                        |
| vitest (`FAIL path > test`, JSON report)         | test file and test name                        |
| Playwright (list output, JSON report)            | spec file and title, merged across browsers    |
| `node --test` (spec summary, TAP)                | test file and test name                        |
| rustc/clippy, `cargo fmt`, tsc, ESLint, Prettier | job and step, with the reported file locations |
| JUnit XML (nextest's report)                     | binary id and test name                        |
| any other failed step                            | job and step                                   |

A test is the same failure whichever job or shard ran it. Only identifiers, file paths and one short excerpt (the identifier line itself, at most 160 characters) leave the parser; no other log text reaches a ticket.

Vitest text headers accept a bare test path, a pipe-wrapped project badge, or a single-token unwrapped badge such as `unit`. The badge does not become part of the test identity. ANSI colors and GitHub job/step framing preserve the same file and test name; malformed headers retain the failed-step fallback (HS2-VQTY1N).

Playwright numbered failures and final summary rows support both named projects and the unnamed default project. Project names are recorded when the reporter prints them (HS2-TF0FE2).

Saved Playwright JSON reports from the web test directory may name a spec relative to `clients/web/tests`. Offline attribution checks the report root and the checkout's tracked files before giving that spec the `tests/…` spelling from the job log. Both inputs then share the test identity and repository path for ranking. Existing qualified paths stay intact. Reports with an absent or unfamiliar root keep their original filenames (HS2-Y2EAB2).

Each Playwright job step classifies its own numbered failures using the summary it emitted. A shard that ends before its summary retains its numbered failures. When the same test appears across steps, a permanent failure takes precedence over a cleared retry and the merged result retains every explicitly reported project name. A failed step with no permanent case gets a step-level failure (HS2-JA68D9).

## Ranking

For each failure, every batch ticket gets its strongest signal:

| Signal                 | Weight | Meaning                                                                                                                              |
| ---------------------- | -----: | ------------------------------------------------------------------------------------------------------------------------------------ |
| `failure_file_changed` |    0.9 | The ticket changed the failing test file or a file a diagnostic names.                                                               |
| `imports_changed`      |    0.6 | The failing script test's relative runtime imports reach a changed file.                                                             |
| `exercised_by_spec`    |    0.6 | The HS2-N7EY18 browser exercise index (`scripts/gate-browser-exercise.mjs`) selects the failing spec for the ticket's changes.       |
| `covers_changed`       |   0.55 | Per-test coverage (`--coverage`) shows the failing test executing a changed file (HS2-73RY95).                                       |
| `module_uses_changed`  |    0.5 | The failing Rust test's module, or the module a tests module sits in, directly uses a changed module of the same crate (HS2-73RY95). |
| `same_crate`           |   0.45 | The ticket changed the failing Rust test's crate.                                                                                    |
| `crate_dependency`     |    0.3 | The ticket changed a workspace crate the failing crate depends on.                                                                   |
| `area_owner`           |    0.2 | The ticket touched the failure's area: its crate, package or top-level directory, or the area implied by the job name.               |
| `no_signal`            |    0.1 | Nothing connects them.                                                                                                               |

The repository has no CODEOWNERS file, so path ownership means the area that owns a path.

Coverage is read from lcov, grouped by test name (`TN:`). A name is a test file (resolved like a failure's paths) or a test id; for nextest, the test path without the binary. Only source records with at least one hit line count. Suite-level lcov, whose test name is empty, cannot say what one failing test ran, so it is ignored. vitest and the migrator emit only suite-level lcov.

**Per-test coverage from CI (HS2-WJFE7P).** When the instrumented test run of the `coverage (Rust, gated)` job fails, two steps follow it, and a green run skips both:

- `scripts/failing-test-coverage.mjs` reads the failed tests from that run's nextest JUnit report (at most five; ids that cannot go in a filter are skipped and counted). For each one it clears the profiles, reruns that test alone with `cargo llvm-cov nextest --no-report -E 'binary_id(..) & test(=..)'` against the instrumented build already in the target directory, so nothing rebuilds, and writes its `cargo llvm-cov report --lcov` with every record labelled `TN:<test path>`.
- The step uploads the result as the `failing-test-coverage-lcov` artifact.

Measured locally on 2026-12-08 against the whole-workspace instrumented build: one failing test took 19 s end to end, mostly the workspace-wide `llvm-cov report`. Its lcov resolved to the one repository file the test executes. So the five-test cap bounds the added time on a red run to a few minutes, and the step has a 30-minute timeout. A rerun that passes as a flake still records what it executed, because the coverage, not the outcome, is the signal. With `--run`, attribution downloads that artifact when the run has one and ranks with it as if it were given with `--coverage`. A green run, or one from before the artifact existed, adds none, so batch (HS2-9G0M3V) and CI-staged (HS2-GT57BQ) attribution use it without a new flag. This was chosen over a per-test map of every test on every run: attribution only asks about the tests that failed, a full map would need thousands of profile exports per run, and the rerun covers the exact red commit. Limits:

- A Rust failure seen only by `fmt · clippy · test`, and not by the coverage job, has no coverage.
- vitest, Playwright and migrator failures stay suite-level.

The Rust module graph reads `crate::`, `super::`, `self::` and the crate's own name (from its integration tests), in `use` items, `use` brace groups and expressions, and resolves each to the deepest module file it names. A `#[path = "foo_tests.rs"] mod tests;` sibling is the module `foo::tests`, so its `super` is `foo`. A nextest test path through such a module names both files, and the module it tests keeps `failure_file_changed`. Uses are direct: the failing file's, plus those of the module it tests when it reaches that module through `super`. Uses are not chained through the crate, other crates are left to `crate_dependency`, and the crate root (`lib.rs`, `main.rs`) never counts as a used module, so the signal separates one module from the rest of its crate.

When any ticket has a signal, only the tickets with a signal are suspects. Otherwise every batch ticket is an equal suspect. A suspect's confidence is its weight divided by the larger of 1 and the suspects' total weight, labelled high (60% or more), medium (30% or more) or low. Thus one strong suspect stays high, tied suspects split the share, and a lone weak signal stays low. A path that matches no repository file is listed as unknown, and the failure falls back to the job's area.

## Follow-ups

Each distinct failure gets one high-priority bug tagged `ci-failure-attribution`. It lists the failure identity, job and step, resolved and unknown files, batch id, CI run (link, attempt and head), the excerpt, a table of ranked suspects with qualified ids, confidence and reasons, and a one-line reasoning. Each suspect in the same store receives a typed follow-up link (`hotsheet-cli link-follow-up`) and a `## CI failure suspect` back-link note.

Writes are idempotent by run and failure identity. The bug's body ends with a `ci-failure-attribution: <key>` marker, where the key is a hash of the run id and failure identity. A re-run finds the bug by tag and marker, then adds only missing links and notes. An interrupted run is repaired by running it again. A suspect on another connection is not guessed at: it is listed in the bug and reported under `unsupported` in the output, because a cross-connection link needs that provider's own write path.

## Flaky failures

A failure that appears in an earlier attempt but not in the latest, a run whose latest attempt is green, a nextest retry that passed, and a Playwright `flaky` entry are recorded as flaky. They get no attributed follow-up. As [test-quarantine.md](test-quarantine.md) requires for a test that needed a retry, each one gets a flake bug tagged `ci-failure-attribution` and `flaky-test`, with no suspect links. Its key is the failure identity alone, so a later run reuses the ticket and adds one occurrence note per run.

## Batch completion

Batch mode supplies the manifest and invokes the command after a red covering run (HS2-9G0M3V). Its completion rule, that a ticket completes only once each failure its batch caused has a linked follow-up, reads the `filed` output.
