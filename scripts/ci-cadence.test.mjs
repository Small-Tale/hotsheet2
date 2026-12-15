import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import { decide, startedFullRuns, WINDOW_MINUTES } from './ci-cadence.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const head = 'a'.repeat(40);
const older = 'b'.repeat(40);
const now = Date.parse('2026-12-10T12:00:00Z');
const minutesAgo = (minutes) => new Date(now - minutes * 60_000).toISOString();
const run = (id, overrides = {}) => ({
  databaseId: id,
  workflowName: 'CI',
  headBranch: 'main',
  event: 'workflow_dispatch',
  status: 'completed',
  conclusion: 'success',
  headSha: older,
  createdAt: minutesAgo(30),
  ...overrides,
});

test('HS2-WKEN4X a push dispatches a full run only when none started in the window', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(
    { ...decide({ event: 'push', headSha: head, now, runs: [] }), reason: undefined },
    { dispatch: true, quick: false, reason: undefined },
  );
  const recent = decide({ event: 'push', headSha: head, now, runs: [run(7)] });
  assert.equal(recent.dispatch, false);
  assert.equal(recent.quick, true);
  assert.match(recent.reason, /run 7/);
  // The window edge is inclusive; one minute past it is due again.
  assert.equal(decide({ event: 'push', headSha: head, now, runs: [run(8, { createdAt: minutesAgo(WINDOW_MINUTES) })] }).dispatch, false);
  assert.equal(decide({ event: 'push', headSha: head, now, runs: [run(9, { createdAt: minutesAgo(WINDOW_MINUTES + 1) })] }).dispatch, true);
});

test('HS2-WKEN4X a queued, running or failed full run counts as started; a cancelled one does not', ROOT_TEST_OPTIONS, () => {
  for (const overrides of [
    { status: 'queued', conclusion: '' },
    { status: 'in_progress', conclusion: '' },
    { conclusion: 'failure' },
    { event: 'push' },
  ])
    assert.equal(decide({ event: 'push', headSha: head, now, runs: [run(1, overrides)] }).quick, true, JSON.stringify(overrides));
  for (const overrides of [
    { conclusion: 'cancelled' },
    { conclusion: 'skipped' },
    { workflowName: 'CI quick' },
    { workflowName: 'Platforms' },
    { event: 'schedule' },
    { event: 'pull_request' },
    { headBranch: 'integration' },
    { headSha: 'short' },
    { createdAt: 'invalid' },
  ])
    assert.equal(decide({ event: 'push', headSha: head, now, runs: [run(1, overrides)] }).dispatch, true, JSON.stringify(overrides));
  assert.deepEqual(startedFullRuns([null, run(2)]).map((entry) => entry.databaseId), [2]);
});

test('HS2-WKEN4X the schedule dispatches only for an uncovered head and never runs cheap jobs', ROOT_TEST_OPTIONS, () => {
  const uncovered = decide({ event: 'schedule', headSha: head, now, runs: [run(1, { createdAt: minutesAgo(WINDOW_MINUTES + 1) })] });
  assert.deepEqual([uncovered.dispatch, uncovered.quick], [true, false]);
  const covered = decide({ event: 'schedule', headSha: head, now, runs: [run(2, { headSha: head, createdAt: minutesAgo(600) })] });
  assert.deepEqual([covered.dispatch, covered.quick], [false, false]);
  const failed = decide({ event: 'schedule', headSha: head.toUpperCase(), now, runs: [run(3, { headSha: head, conclusion: 'failure' })] });
  assert.equal(failed.dispatch, false);
  assert.equal(decide({ event: 'schedule', headSha: head, now, runs: [run(4, { headSha: head, conclusion: 'cancelled' })] }).dispatch, true);
});

test('HS2-8MQ8WH scheduled CI shares the push cooldown even for a new main head', ROOT_TEST_OPTIONS, () => {
  for (const minutes of [106, WINDOW_MINUTES, WINDOW_MINUTES + 1]) {
    const runs = [run(1, { createdAt: minutesAgo(minutes) })];
    const scheduled = decide({ event: 'schedule', headSha: head, now, runs });
    const pushed = decide({ event: 'push', headSha: head, now, runs });
    assert.equal(scheduled.dispatch, minutes > WINDOW_MINUTES, `${minutes} minutes`);
    assert.equal(scheduled.dispatch, pushed.dispatch);
    assert.equal(scheduled.quick, false);
  }
});

test('HS2-WKEN4X refuses other events and malformed input', ROOT_TEST_OPTIONS, () => {
  assert.throws(() => decide({ event: 'workflow_dispatch', headSha: head, now, runs: [] }), /does not decide/);
  assert.throws(() => decide({ event: 'push', headSha: 'abc', now, runs: [] }), /full head commit/);
  assert.throws(() => decide({ event: 'push', headSha: head, now: Number.NaN, runs: [] }), /finite/);
  assert.throws(() => decide({ event: 'push', headSha: head, now, runs: {} }), /non-array/);
});

test('HS2-WKEN4X CI runs only full on main and CI quick calls it for the cheap jobs', ROOT_TEST_OPTIONS, () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const quick = readFileSync(new URL('../.github/workflows/ci-quick.yml', import.meta.url), 'utf8');
  const triggers = ci.slice(ci.indexOf('\non:\n'), ci.indexOf('\nconcurrency:'));
  assert.match(triggers, /push:\n {4}branches: \[integration\]\n/);
  assert.match(triggers, /workflow_dispatch:/);
  assert.match(triggers, /workflow_call:/);
  // Every heavy job is skipped in a quick call; the cheap jobs are not.
  for (const job of ['webkit-popup', 'coverage', 'browser-full', 'browser-full-report']) {
    const body = ci.slice(ci.indexOf(`\n  ${job}:\n`) + 1).split(/\n {2}[a-z0-9-]+:\n/)[0];
    assert.match(body, /\n {4}if: \$\{\{ (always\(\) && )?!inputs\.quick \}\}\n/, job);
  }
  for (const job of ['check', 'windows-cfg', 'live-server-suites']) {
    const body = ci.slice(ci.indexOf(`\n  ${job}:\n`) + 1).split(/\n {2}[a-z0-9-]+:\n/)[0];
    const jobHeader = body.split('\n    steps:')[0];
    assert.doesNotMatch(jobHeader, /inputs\.quick/, job);
  }
  assert.match(ci, /group: ci-\$\{\{ github\.workflow \}\}-\$\{\{ inputs\.quick && 'quick' \|\| 'full' \}\}-/);
  assert.match(quick, /^name: CI quick$/m);
  assert.match(quick, /push:\n {4}branches: \[main\]/);
  assert.match(quick, /schedule:/);
  assert.match(quick, /node scripts\/ci-cadence\.mjs/);
  assert.match(quick, /uses: \.\/\.github\/workflows\/ci\.yml/);
  assert.match(quick, /quick: true/);
  assert.match(quick, /needs\.cadence\.outputs\.quick == 'true'/);
});

test('HS2-YW8E2F reports web coverage once on full main CI only', ROOT_TEST_OPTIONS, () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const check = ci.slice(ci.indexOf('\n  check:'), ci.indexOf('\n  windows-cfg:'));
  const step = (name) => check.split(`\n      - name: ${name}\n`)[1]?.split('\n      - name: ')[0] ?? '';
  const scope = "${{ !inputs.quick && github.ref == 'refs/heads/main' && github.workflow == 'CI' }}";
  const web = step('Web client lint, typecheck, unit tests, and production build');
  assert.ok(web.includes(`WEB_UNIT_COVERAGE: ${scope}`));
  assert.match(
    web,
    /coverage_args=\(\)\n\s*if \[\[ "\$WEB_UNIT_COVERAGE" == true \]\]; then\n\s*coverage_args\+=\(--coverage\)\n\s*fi/,
  );
  assert.deepEqual(
    web.match(/^.*npm run test:unit.*$/gm)?.map((line) => line.trim()),
    [
      'HOTSHEET_VITEST_BUILD=always npm run test:unit -- --reporter=default --reporter=json --outputFile.json=target/vitest-report.json "${coverage_args[@]}"',
    ],
  );
  const upload = step('Upload web unit coverage (LCOV)');
  assert.ok(upload.includes(`if: ${scope}`));
  assert.match(
    upload,
    /name: web-unit-coverage-lcov\n\s*path: clients\/web\/target\/web-unit-coverage\/lcov\.info\n\s*if-no-files-found: error/,
  );
});
