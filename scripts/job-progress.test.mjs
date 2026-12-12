import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { JobProgress } from './job-progress.mjs';
import JobVitestReporter from './job-vitest-reporter.mjs';
import JobPlaywrightReporter from './job-playwright-reporter.mjs';
import { gateJobKey, gateJobProgress, launchGateJob } from './job-gate-progress.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

function capture() {
  const rows = [];
  return { rows, write: (line) => rows.push(JSON.parse(line.slice('HOTSHEET_JOB_V1 '.length))) };
}

test('HS2-YD292M bounded snapshots have stable identities and increasing sequences', ROOT_TEST_OPTIONS, () => {
  const c = capture();
  const progress = new JobProgress(c.write);
  progress.suite('one', 'Synthetic', { total: 3, passed: 1 });
  progress.suite('one', 'Synthetic', { total: 3, passed: 2 });
  progress.suite('one', 'Synthetic', { total: 1, passed: 2 });
  progress.suite('bad', 'Synthetic', { passed: Infinity });
  assert.equal(c.rows.length, 2);
  assert.equal(c.rows[0].id, c.rows[1].id);
  assert.deepEqual(
    c.rows.map((r) => r.seq),
    [1, 2],
  );
  for (let i = 0; i < 600; i += 1) progress.suite(`bounded-${i}`, 'x'.repeat(5000));
  assert.equal(c.rows.length, 513);
  assert.ok(c.rows.every((r) => r.label.length <= 160));
});

test('HS2-YD292M Vitest snapshots count final case states and collection failures', ROOT_TEST_OPTIONS, () => {
  const c = capture();
  const reporter = new JobVitestReporter(c);
  const states = ['passed', 'failed', 'skipped', 'pending'];
  const module = {
    id: 'module',
    relativeModuleId: 'synthetic.test.ts',
    children: {
      *allTests() {
        for (const state of states) yield { result: () => ({ state }) };
      },
    },
    state: () => 'failed',
  };
  reporter.onTestRunStart([{ taskId: 'module', moduleId: '/synthetic/synthetic.test.ts' }]);
  reporter.onTestModuleCollected(module);
  reporter.onTestCaseResult({ module });
  reporter.onTestModuleEnd(module);
  assert.equal(new Set(c.rows.map((r) => r.id)).size, 1);
  assert.equal(c.rows.at(-1).status, 'failed');
  assert.deepEqual(
    [c.rows.at(-1).passed, c.rows.at(-1).failed, c.rows.at(-1).skipped, c.rows.at(-1).total],
    [1, 1, 1, 4],
  );
  assert.ok(c.rows.every((r) => !r.label.startsWith('/')));
});

test('HS2-YD292M Playwright retries replace results and missing cases cannot pass', ROOT_TEST_OPTIONS, () => {
  const c = capture();
  const reporter = new JobPlaywrightReporter(c);
  const cases = ['a', 'b'].map((id) => ({
    id,
    expectedStatus: 'passed',
    location: { file: '/synthetic/example.spec.ts' },
    parent: { project: () => ({ name: 'synthetic' }) },
  }));
  reporter.onBegin({}, { allTests: () => cases });
  reporter.onTestEnd(cases[0], { status: 'failed', retry: 0 });
  reporter.onTestEnd(cases[0], { status: 'passed', retry: 1 });
  reporter.onTestEnd(cases[0], { status: 'failed', retry: 0 });
  reporter.onTestEnd(cases[0], { status: 'passed', retry: 1 });
  reporter.onEnd({ status: 'passed' });
  assert.equal(c.rows.at(-1).passed, 1);
  assert.equal(c.rows.at(-1).failed, 0);
  assert.equal(c.rows.at(-1).status, 'failed');
  reporter.onEnd({ status: 'interrupted' });
  assert.equal(c.rows.at(-1).status, 'cancelled');
});

test('HS2-YD292M gate identity ignores receipts and maps all selected transitions', ROOT_TEST_OPTIONS, () => {
  const checks = [
    { cwd: '.', command: 'synthetic first', estimateMs: 10 },
    { cwd: '.', command: 'synthetic second', estimateMs: 20 },
  ];
  const key = gateJobKey(checks);
  assert.equal(key, gateJobKey(checks.map((s) => ({ ...s, estimateMs: 999, key: 'another-tree' }))));
  assert.notEqual(key, gateJobKey([...checks].reverse()));
  assert.throws(() => gateJobProgress(checks, 'wrong'), /changed/);
  const c = capture();
  const progress = gateJobProgress(checks, key, c.write, 100);
  progress.report(checks[0], 'active');
  progress.report(checks[0], 'succeeded');
  progress.report(checks[1], 'skipped');
  assert.deepEqual(
    c.rows.map((r) => r.status),
    ['pending', 'pending', 'active', 'succeeded', 'skipped'],
  );
  assert.ok(c.rows.every((r) => r.eta_ms === 130));
  const unknown = capture();
  gateJobProgress(
    [{ ...checks[0], estimateMs: null }],
    gateJobKey([{ ...checks[0], estimateMs: null }]),
    unknown.write,
  );
  assert.equal(unknown.rows[0].eta_ms, undefined);
});

test('HS2-YD292M gate launch is one owned invocation with qualified ticket and scrubbed environment', ROOT_TEST_OPTIONS, () => {
  const checks = [{ cwd: '.', command: 'synthetic' }];
  let call;
  const code = launchGateJob('/synthetic', checks, ['--job', '--ticket', 'connection:native'], {
    env: { HOTSHEET_CLI: 'synthetic-cli', GIT_DIR: '/sentinel' },
    spawn: (...args) => {
      call = args;
      return { status: 7 };
    },
  });
  assert.equal(code, 7);
  assert.equal(call[0], 'synthetic-cli');
  assert.ok(call[1].includes('connection:native'));
  assert.equal(call[1].filter((arg) => arg === '--job').length, 0);
  assert.equal(call[1].filter((arg) => arg === gateJobKey(checks)).length, 2);
  assert.equal(call[2].env.GIT_DIR, undefined);
});

test('HS2-E6Z4TE real missing Jobs executable reports only its basename and error code', ROOT_TEST_OPTIONS, (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'hs2-job-launch-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  assert.throws(
    () =>
      launchGateJob(repo, [], ['--job', '--test-plan', 'synthetic-plan-argument'], {
        env: { HOTSHEET_CLI: join(repo, 'synthetic-parent', 'missing-hotsheet-cli') },
      }),
    { message: 'Could not launch the check Job using missing-hotsheet-cli (ENOENT).' },
  );
});

test('HS2-E6Z4TE malformed Jobs spawn details use bounded fallback labels', ROOT_TEST_OPTIONS, () => {
  const error = Object.assign(new Error('synthetic raw spawn message'), {
    path: `C:\\synthetic-parent\\${'x'.repeat(81)}`,
    code: `${'A'.repeat(32)}1`,
    spawnargs: ['synthetic-sensitive-argument'],
  });
  assert.throws(() => launchGateJob('/synthetic', [], ['--job'], { spawn: () => ({ error }) }), {
    message: 'Could not launch the check Job using CLI executable (unknown error).',
  });
});

test('HS2-E6Z4TE synchronous Jobs spawn errors also use bounded diagnostics', ROOT_TEST_OPTIONS, () => {
  const error = Object.assign(new Error('synthetic raw spawn message'), {
    path: 'C:\\synthetic-parent\\hotsheet-cli.exe',
    code: 'EACCES',
  });
  assert.throws(
    () =>
      launchGateJob('/synthetic', [], ['--job'], {
        spawn: () => {
          throw error;
        },
      }),
    { message: 'Could not launch the check Job using hotsheet-cli.exe (EACCES).' },
  );
});
