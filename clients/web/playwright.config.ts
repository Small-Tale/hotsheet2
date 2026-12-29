import { randomUUID } from 'node:crypto';
import { mkdirSync, mkdtempSync } from 'node:fs';
import { availableParallelism, getPriority, loadavg, setPriority, tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { defineConfig } from '@playwright/test';

import { browserCoverageEnabled } from './scripts/browser-coverage.mjs';
import { holdRunnerWebkitSlots } from './scripts/browser-slots.mjs';
import { recordBridgeOwner, releaseBridgeHome, sweepAbandonedBridgeHomes } from './scripts/playwright-bridge-home.mjs';
import { playwrightServerPort } from './scripts/playwright-port.mjs';
import { playwrightTestArgs, runnerWebkitGuard } from './scripts/playwright-webkit-guard.mjs';
import {
  localPlaywrightWorkers,
  localProviderParallelWorkers,
  lowerPlaywrightPriority,
} from './scripts/playwright-workers.mjs';
import {
  isolateAiToolProbes,
  isolateHostHealthSampler,
  isolateHostLaunchers,
  isolateLaunchedSession,
  isolateNativeSecrets,
} from './scripts/test-ai-tool-isolation.mjs';
import { playwrightRetries, quarantineGrepInvert } from './src/test-quarantine';

// Before any worker, browser, or web server starts: they inherit the lowered priority (HS2-FVT34A).
lowerPlaywrightPriority({ getPriority, setPriority }, process.env);
// Fixture servers and CLIs inherit this and never run installed AI tools (HS2-F6R2HQ).
isolateAiToolProbes();
isolateHostHealthSampler();
isolateNativeSecrets();
// Every server a worker, fixture or binary starts refuses open, reveal and diff tool launches on
// every platform, including Windows where no owner PID marks a test run (HS2-69PZNK, HS2-VDQTJ8).
isolateHostLaunchers();
// No worker, browser, web server or binary inherits a launched session's live server route
// or terminal and actor identity (HS2-KDVHN5).
isolateLaunchedSession();
// Concurrent WebKit across sessions has aborted WindowServer. Every local WebKit browser holds a
// machine-wide `browser-engines` slot; without that pool, refuse repeated local WebKit and warn on
// any local WebKit run (HS2-CKHSM5, HS2-M6TZB5).
const webkitGuard = runnerWebkitGuard();
if (webkitGuard.warn) console.warn(webkitGuard.warn);
if (webkitGuard.refuse) throw new Error(webkitGuard.refuse);
const localWorkers = localPlaywrightWorkers({
  cpus: availableParallelism(),
  load1: loadavg()[0] ?? 0,
  override: process.env.HOTSHEET_PLAYWRIGHT_WORKERS,
  ci: Boolean(process.env.CI),
});
const runnerArgs = playwrightTestArgs(process.argv);
const providerWorkers = localProviderParallelWorkers({
  args: runnerArgs,
  workers: localWorkers,
  override: process.env.HOTSHEET_PLAYWRIGHT_WORKERS,
  ci: Boolean(process.env.CI),
});
// `--browser webkit|all` launches a WebKit browser per worker: the runner holds one slot per worker
// before any worker starts, and runs only as many workers as it holds slots (HS2-M6TZB5).
const runnerSlots = await holdRunnerWebkitSlots({
  args: runnerArgs,
  env: process.env,
  workers: localWorkers,
});

// A free port per run unless HOTSHEET_WEB_TEST_PORT names one; workers inherit the runner's choice
// (HS2-6WH4PQ). Readiness still proves this run's own Vite answers (HS2-BJ00D1).
const port = playwrightServerPort(process.env);
const serverId = randomUUID();
const viteCacheDir = mkdtempSync(join(tmpdir(), 'hotsheet-playwright-vite-'));
// The dev bridge never sees the developer's real Hot Sheet homes: their remote registry, machine
// secrets, bootstrap server, or HS1 data (HS2-9NB1KA). Fixture servers name their own homes.
const bridgeHome = mkdtempSync(join(tmpdir(), 'hotsheet-playwright-home-'));
const bridgeLegacyHome = mkdtempSync(join(tmpdir(), 'hotsheet-playwright-legacy-home-'));
// Legacy visual captures remain easy to inspect, with portable package-relative paths.
// These are separate from Playwright's rotated output and safe alongside Kerf doctor scans.
for (const directory of ['claude', 'claude-501'])
  mkdirSync(join('target', 'visual-captures', directory), { recursive: true });
// Stop the bootstrap server the bridge starts under its home before the home is removed; removing the
// directory alone left that detached server running after every run (HS2-B0WP94).
process.once('exit', () => {
  releaseBridgeHome({ home: bridgeHome, directories: [viteCacheDir, bridgeHome, bridgeLegacyHome] });
});
// A runner killed outright (SIGKILL) never reaches that handler, so its server and directories
// outlive it. Each run records its owner, and the next runner releases homes whose owner is gone
// (HS2-P69XHN). Workers load this config too; only the runner sweeps.
recordBridgeOwner({ home: bridgeHome, directories: [viteCacheDir, bridgeHome, bridgeLegacyHome] });
if (process.env.TEST_WORKER_INDEX === undefined) sweepAbandonedBridgeHomes({ root: tmpdir() });

// HS2-SZ9NE2: keep local incident timelines across sequential or concurrent runners.
const progressDirectory =
  !process.env.CI && !runnerArgs?.includes('--list') ? process.env.HOTSHEET_PLAYWRIGHT_PROGRESS_DIR : undefined;
const progressReporter = fileURLToPath(new URL('../../scripts/playwright-shard-progress.mjs', import.meta.url));

export default defineConfig({
  testDir: 'tests',
  // Opt-in Chromium coverage maps `@playwright/test` to the collecting fixture (HS2-FPXSD0);
  // `npm run coverage:browser` sets it and writes the report. Ordinary runs keep the real package.
  ...(browserCoverageEnabled(process.env) ? { tsconfig: './tsconfig.browser-coverage.json' } : {}),
  // Fails the run when any spec wrote Hot Sheet setup output (AGENTS.md, .mcp.json, skills, ...) into
  // this package or the repository root; the bridge also refuses repository project roots (HS2-14BRKF).
  globalSetup: './scripts/setup-output-leak-guard.mjs',
  ...(progressDirectory ? { reporter: [['list'], [progressReporter, { outputDirectory: progressDirectory }]] } : {}),
  // Kerf doctor scans this package while browser tests run. Keep Playwright's rotated output
  // under a generated directory that Kerf, ESLint, stable-dev, and Git all exclude (HS2-ZJJ4K6).
  outputDir: 'target/playwright-test-results',
  // One shared Vite dev server serves every worker; scale parallelism to the machine's existing load
  // and give whole flows and assertions headroom for a busy CPU (HS2-MHPHZB). `--workers` or
  // HOTSHEET_PLAYWRIGHT_WORKERS still overrides the count; local WebKit runs as many workers as it
  // holds slots (HS2-M6TZB5).
  workers: runnerSlots?.workers ?? providerWorkers ?? localWorkers,
  ...(providerWorkers === undefined ? {} : { fullyParallel: true }),
  // Known flakes titled `@quarantine <slug>` are skipped unless HOTSHEET_RUN_QUARANTINED=1;
  // docs/test-quarantine.md tracks each one (HS2-3PX1E4).
  grepInvert: quarantineGrepInvert(),
  // Only CI's full browser suite retries, at most twice, and its job summary lists every test that
  // needed a retry; each one gets a follow-up ticket (docs/test-quarantine.md, HS2-8YHY6V). Local runs
  // and the required `@ci-smoke` group never retry.
  retries: playwrightRetries(),
  timeout: 10 * 60_000,
  expect: { timeout: 60_000 },
  webServer: {
    timeout: 10 * 60_000,
    // The runner's stdin pipe bounds the server's lifetime: a runner ended by SIGTERM or SIGKILL
    // skips Playwright's teardown of this detached group, so EOF stops Vite instead (HS2-F6F8MA).
    // `exec` makes the launcher replace Playwright's `sh -c` and lead the group it sweeps: Ubuntu's
    // dash otherwise keeps the shell as leader and the launcher's same-group sweep never runs.
    // Windows runs the command through cmd.exe, which has no `exec` and no process groups.
    command: `${process.platform === 'win32' ? '' : 'exec '}node scripts/owned-server.mjs --exit-on-stdin-eof -- node node_modules/vite/bin/vite.js --host 127.0.0.1 --port ${port}`,
    url: `http://127.0.0.1:${port}/__hotsheet-test-server/${serverId}`,
    reuseExistingServer: false,
    env: {
      HOTSHEET_VITE_CACHE_DIR: viteCacheDir,
      HOTSHEET_WEB_STABLE_DEV: '1',
      HOTSHEET_WEB_TEST_SERVER_ID: serverId,
      HOTSHEET_HOME: bridgeHome,
      HOTSHEET_LEGACY_HOME: bridgeLegacyHome,
      // The native bootstrap leaves the owned Vite group. The Unix test-server watcher follows
      // the exact Vite process so the bootstrap also stops when the runner is killed (HS2-KKB66R).
      ...(process.platform === 'win32' ? {} : { HOTSHEET_TEST_SERVER_OWNER_PID: 'host' }),
      // HS2-69PZNK: every server the bridge starts refuses host launchers (open, reveal, diff tool).
      HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS: '1',
    },
  },
  use: { baseURL: `http://127.0.0.1:${port}` },
});
