# Flaky-test quarantine

A test that fails intermittently for reasons unrelated to the change under test is
**quarantined**: it is skipped by default, so it neither blocks a gate nor triggers a
"just rerun it" loop, and it stays listed here until its fix ticket lands (HS2-3PX1E4).
Quarantine is a holding state, not a fix. Every entry names an open ticket that owns the
repair, and fixing the test removes both its marker and its row.

## Tests that needed a retry

Only CI's full browser suite (`browser-full`) retries a failed Playwright test, at most twice
(HS2-8YHY6V). Local runs and the required `@ci-smoke` and `@ci-webkit` groups never retry.
A test that passes only on a retry does not fail the job, but it stays visible: the merged
HTML report marks it flaky, and the `browser-full-report` job summary lists it under
"Browser tests that needed a retry" (`scripts/playwright-retries.mjs`), with a warning
annotation for each.

**A test that needs a retry gets a follow-up ticket.** File (or reuse) a bug ticket for its
root cause, with the CI run and the failed attempt's error as evidence. A retry is a
reprieve, not a fix. If the test keeps needing retries before its fix lands, quarantine it
below.

## Quarantining a test

1. File (or reuse) a bug ticket that describes the flake and its evidence.
2. Add the marker naming that ticket:
   - **Rust:** `#[ignore = "quarantine HS2-XXXXXX: <reason>"]`. Run quarantined Rust
     tests with `cargo nextest run --run-ignored only -E 'test(<name>)'`.
   - **Vitest (`clients/web`):** `it.skipIf(quarantined('HS2-XXXXXX'))('<name>', ...)` with
     `quarantined` from `src/test-quarantine.ts`.
   - **Playwright (`clients/web`):** put `@quarantine HS2-XXXXXX` in the test title.
     `playwright.config.ts` excludes `@quarantine` titles.
3. Add a row below. Set `HOTSHEET_RUN_QUARANTINED=1` to run the quarantined Vitest and
   Playwright tests anyway, for example while fixing one.

`scripts/check-test-quarantine.mjs` runs in CI and fails when a marker has no row, or a
row has no marker.

## Native file-event latency

A file-watcher test that times out while `fseventsd` is backlogged (busy builds or other
churn in the shared temp directory) is not a flake to quarantine: the event was late, not
lost (HS2-P702Y8, HS2-BN9MMJ). Watcher consumers are tested on the in-process stream
(`hotsheet_jobs::watch::InProcessStream`, or the store watcher's `StartupHooks::stream`).
Each module keeps one real-stream smoke test, and the platform adapter's own tests stay
real; those wait on ordered delivery (a marker written after the events they check) up to
`REAL_STREAM_TEST_BOUND`, never on a quiet window. A real-stream test that still times out
past that bound gets a ticket with a retries-off reproduction, as any other.

The same rule holds for Node `fs.watch` in `clients/web`. On macOS, closing a directory
watcher blocks the event loop until `fseventsd` re-registers the process's stream, so a
real watcher inside an ordinary unit test can push it past its timeout under load
(HS2-E0185C). Inject the module's watcher seam (for example `WatchDirectory` in
`src/migration-jobs.ts`) and keep one real-watcher smoke test bounded like
`REAL_STREAM_TEST_BOUND`. libuv also discards FSEvents batches that `fseventsd` flags as
user- or kernel-dropped, so under a backlog a change on a live stream can be lost, not only
late (HS2-G64AHV). A Node smoke test therefore re-sends its change at the module's re-read
interval until the stream reports it, rather than assuming one write is delivered.
A test whose subject is not file watching does not wait on `fs.watch` at all: it re-reads the
state it waits for, bounded by the test's abort signal. The browser-slot handoff case waited on
a directory watcher for the contender's published claim waiter; a publish that landed before the
stream registered never fired, so the case hung at its timeout, most visibly in the gate's
`-t` reruns (HS2-3H33AY).

## Windows Chromium ERR_NO_BUFFER_SPACE

On the hosted Windows runners Chromium occasionally fails a single loopback request with
`net::ERR_NO_BUFFER_SPACE` (WSAENOBUFS). The failed request can be the first navigation of a
freshly launched browser, so the page shows the launcher's "Could not load /src/main.tsx" or
nothing at all (HS2-BHXWGP). It happens about once in 3,000 to 7,000 page boots on both
architectures. The host is not starved: in Platforms 52532104107 and 52532109106, samples taken
at each recurrence showed free ephemeral ports, over 11 GB of available memory, commit well under
its limit, and ordinary nonpaged pool, handle and connection counts. A boot-only stress spec with
no routes, fixture servers or stores reproduced it, so the test that hits it is a bystander.

Whatever the test, a retried attempt whose failure names `net::ERR_NO_BUFFER_SPACE` belongs to
HS2-BHXWGP. `scripts/playwright-retries.mjs` lists such a test under "Known cause" in the job
summary and in its warning. Reuse that ticket and add the run as evidence; do not file a new
per-test ticket. A test that also fails for another reason, or fails without that error, still gets
its own ticket. Neither the shared boot waits nor the specs retry or reload on this error.

## Wall-clock budgets

A latency budget is not a flake to quarantine either. The parallel browser suite shares a
2-vCPU CI shard between two workers and the Vite server, so a single wall-clock sample there
measures the runner as much as the app: the 138-ticket interaction profile painted in
107-227 ms on a shard for a build that paints in 40-100 ms on one local worker (HS2-WGZMQE).
The parallel suite therefore pins structure (every interaction reports its sample, render
pass counts, no work inside the click), and `npm run test:performance` in `clients/web`
enforces the budget on one worker as the median of repeated warm rounds, as the terminal
grid does (HS2-9PDWMK) and the cached project switch does: it takes about 17 ms locally,
measured 107-111 ms on a shard, and scales with CPU (HS2-P1HTNC). An interaction whose
median misses the budget there is an app performance bug, not a test to loosen.

## Quarantined tests

<!-- quarantine:begin -->

| Ticket | Tier | File | Test | Since | Reason |
| ------ | ---- | ---- | ---- | ----- | ------ |

<!-- quarantine:end -->
