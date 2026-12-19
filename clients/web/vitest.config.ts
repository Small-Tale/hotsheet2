import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { configDefaults, defineConfig } from 'vitest/config';

import {
  isolateAiToolProbes,
  isolateHostHealthSampler,
  isolateHostLaunchers,
  isolateLaunchedSession,
  isolateMachineHome,
  isolateNativeSecrets,
} from './scripts/test-ai-tool-isolation.mjs';
import { BINARY_SUITE_POLL_TIMEOUT_MS, BINARY_SUITES } from './scripts/vitest-binary-suites.mjs';

// Before any worker starts: spawned servers and CLIs never run installed AI tools (HS2-F6R2HQ).
isolateAiToolProbes();
isolateHostHealthSampler();
isolateNativeSecrets();
// Every server a worker, fixture or binary starts refuses open, reveal and diff tool launches on
// every platform, including Windows where no owner PID marks a test run (HS2-69PZNK, HS2-VDQTJ8).
isolateHostLaunchers();
// No worker, browser, web server or binary inherits a launched session's live server route
// or terminal and actor identity (HS2-KDVHN5).
isolateLaunchedSession();

const viteCacheDir = mkdtempSync(join(tmpdir(), 'hotsheet-vitest-vite-'));
// Every project's workers inherit a per-run machine home, never the real or an inherited
// `~/.hotsheet2` (HS2-34QFBQ).
const machineHomeRoot = mkdtempSync(join(tmpdir(), 'hotsheet-vitest-home-'));
isolateMachineHome(machineHomeRoot);
process.once('exit', () => {
  rmSync(viteCacheDir, { recursive: true, force: true });
  rmSync(machineHomeRoot, { recursive: true, force: true });
});

const testFiles = ['src/**/*.test.ts', 'scripts/**/*.test.mjs'];

export default defineConfig({
  cacheDir: viteCacheDir,
  test: {
    testTimeout: 10 * 60_000,
    hookTimeout: 10 * 60_000,
    setupFiles: ['./src/source-format-matchers.ts'],
    // HS2-YW8E2F: full main CI passes --coverage to this invocation only. Keep the
    // measured production inventory, including modules the selected tests never import.
    coverage: {
      provider: 'v8',
      reporter: ['lcovonly'],
      reportsDirectory: 'target/web-unit-coverage',
      processingConcurrency: 2,
      excludeAfterRemap: true,
      include: ['src/**/*.{ts,tsx}'],
      exclude: [
        'src/ux-demo/**',
        'src/**/*.d.ts',
        'src/**/*.test.{ts,tsx}',
        'src/**/*.spec.{ts,tsx}',
        'src/source-format-matchers.ts',
        'src/checkout-ticket-counts-fixture.ts',
        'src/test-native-ui-guard.ts',
        'src/test-project-root-guard.ts',
        'src/test-quarantine.ts',
      ],
    },
    // Vitest runs a project's globalSetup only when that project has files in the run. The
    // binary-spawning files form their own project whose setup builds the real CLI/server/
    // migrator once before any worker runs (HS2-A0M8CM); runs that select none of them skip
    // the cargo build entirely (HS2-3PX1E4).
    // Cold ESLint plugin/config loading ran past its default hook budget when it competed
    // with the parallel CI suite. Run its real policy proofs first (HS2-7KXGMC).
    projects: [
      {
        extends: true,
        test: {
          name: 'eslint-policy',
          include: ['src/eslint-policy.test.ts'],
          sequence: { groupOrder: 0 },
          // HS2-JE4KY7: CI=true makes typescript-eslint build whole one-shot programs, which took
          // this worker past the macOS runner's 2 GB heap. Keep the project service's lazy program.
          env: { TSESTREE_SINGLE_RUN: 'false' },
        },
      },
      {
        extends: true,
        test: {
          name: 'unit',
          include: testFiles,
          exclude: [...configDefaults.exclude, ...BINARY_SUITES, 'src/eslint-policy.test.ts', 'src/**/*.dom.test.ts'],
          sequence: { groupOrder: 1 },
        },
      },
      {
        extends: true,
        test: {
          name: 'dom-pilot',
          environment: 'jsdom',
          // HS2-G17TP9: Node 25+ defines a global `localStorage` getter that is `undefined` without
          // `--localstorage-file`, and it shadows jsdom's storage. Keep jsdom's on every Node; on the
          // pinned Node 22 (`.nvmrc`) the flag is already the default.
          execArgv: ['--no-experimental-webstorage'],
          include: ['src/**/*.dom.test.ts'],
          sequence: { groupOrder: 1 },
        },
      },
      {
        extends: true,
        test: {
          name: 'binaries',
          include: BINARY_SUITES,
          globalSetup: ['./scripts/vitest-build-binaries.mjs'],
          // Real servers finish a pass seconds after a kick on a busy host (HS2-H438BK).
          expect: { poll: { timeout: BINARY_SUITE_POLL_TIMEOUT_MS } },
          sequence: { groupOrder: 1 },
        },
      },
    ],
  },
});
