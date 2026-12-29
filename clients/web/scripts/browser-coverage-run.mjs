// Run Playwright with browser coverage, then write the report (HS2-FPXSD0).
//
//   npm run coverage:browser -- [playwright test arguments]
//
// Clears the raw coverage directory, runs `playwright test` with HOTSHEET_BROWSER_COVERAGE=1 and
// the given arguments, and merges whatever the workers wrote even when tests fail. Exits with
// Playwright's status.
import { spawnSync } from 'node:child_process';
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { BROWSER_COVERAGE_ENV, browserCoverageDirectory, formatCoverageSummary } from './browser-coverage.mjs';
import { browserCoverageReport } from './browser-coverage-report.mjs';

const packageRoot = fileURLToPath(new URL('..', import.meta.url));
const directory = browserCoverageDirectory(process.env, packageRoot);
rmSync(directory, { recursive: true, force: true });

const started = performance.now();
const run = spawnSync(
  process.execPath,
  [join(packageRoot, 'node_modules', '@playwright', 'test', 'cli.js'), 'test', ...process.argv.slice(2)],
  { cwd: packageRoot, stdio: 'inherit', env: { ...process.env, [BROWSER_COVERAGE_ENV]: '1' } },
);
const testSeconds = (performance.now() - started) / 1000;

const out = join(directory, 'report');
const reportStarted = performance.now();
const { summary, stats, files } = await browserCoverageReport({ directories: [directory], out });
console.log(
  `Browser coverage (Chromium, ${stats.collected}/${stats.pages} pages, ${files} files): ${formatCoverageSummary(summary)}`,
);
console.log(
  `  Tests ${testSeconds.toFixed(1)} s, report ${((performance.now() - reportStarted) / 1000).toFixed(1)} s. LCOV: ${join(out, 'lcov.info')}`,
);
process.exit(run.status ?? 1);
