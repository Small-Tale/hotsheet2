import assert from 'node:assert/strict';
import {
  existsSync,
  mkdtempSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { test } from 'node:test';

import ShardProgressReporter from './playwright-shard-progress.mjs';
import { verifyPlaywrightShards } from './verify-playwright-shards.mjs';

function fixture(shards) {
  const root = mkdtempSync(resolve(tmpdir(), 'hs2-shard-'));
  const artifacts = resolve(root, 'artifacts');
  const destination = resolve(root, 'merged');
  mkdirSync(artifacts);
  for (const shard of shards) {
    const directory = resolve(artifacts, `playwright-blob-${shard}`);
    mkdirSync(directory);
    writeFileSync(resolve(directory, `report-${shard}.zip`), `synthetic-${shard}`);
  }
  return { root, artifacts, destination };
}

test('HS2-BQ86NN accepts exactly five separate browser shard artifacts', (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4, 5]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const reports = ['report-1.zip', 'report-2.zip', 'report-3.zip', 'report-4.zip', 'report-5.zip'];
  assert.deepEqual(verifyPlaywrightShards(artifacts, destination, 5), reports);
  assert.deepEqual(readdirSync(destination).sort(), reports);
});

test('HS2-BQ86NN refuses the old four-shard set before merging', (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  assert.throws(() => verifyPlaywrightShards(artifacts, destination, 5), /expected.*playwright-blob-5/);
  assert.equal(existsSync(destination), false);
});

test('HS2-6CK09C refuses the observed odd-shard-only CI run before merging', (context) => {
  const { root, artifacts, destination } = fixture([1, 3]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  assert.throws(() => verifyPlaywrightShards(artifacts, destination, 4), /expected.*playwright-blob-2/);
  assert.equal(existsSync(destination), false);
});

test('HS2-6CK09C refuses a wrong or extra report inside a named shard', (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  writeFileSync(resolve(artifacts, 'playwright-blob-2', 'unexpected.zip'), 'synthetic');
  assert.throws(() => verifyPlaywrightShards(artifacts, destination, 4), /Invalid playwright-blob-2 artifact/);
  assert.equal(existsSync(destination), false);
});

test('HS2-BQ86NN keeps the workflow label, Playwright split and preflight on the same five shards', () => {
  const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const localGate = readFileSync(new URL('./check-full.sh', import.meta.url), 'utf8');
  const gatePlan = readFileSync(new URL('./gate-plan.mjs', import.meta.url), 'utf8');
  assert.match(workflow, /shard: \[1, 2, 3, 4, 5\]/);
  assert.match(workflow, /name: Full Playwright suite \(shard \$\{\{ matrix\.shard \}\}\/5\)/);
  assert.match(workflow, /--shard=\$\{\{ matrix\.shard \}\}\/5 --fully-parallel --workers=2/);
  assert.ok(
    workflow.indexOf('name: Require every browser shard report') >
      workflow.indexOf('name: Download the shard blob reports'),
  );
  assert.ok(
    workflow.indexOf('name: Merge the shard reports') > workflow.indexOf('name: Require every browser shard report'),
  );
  assert.match(
    workflow,
    /verify-playwright-shards\.mjs clients\/web\/all-blob-reports clients\/web\/verified-blob-reports 5/,
  );
  assert.doesNotMatch(workflow, /merge-multiple: true/);
  assert.match(workflow, /run: node --test scripts\/verify-playwright-shards\.test\.mjs/);
  assert.match(localGate, /node --test scripts\/verify-playwright-shards\.test\.mjs/);
  assert.match(gatePlan, /\.::node --test scripts\/verify-playwright-shards\.test\.mjs/);
});

test('HS2-BQ86NN keeps started and completed attempts readable before Playwright finalizes', (context) => {
  const { root } = fixture([]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const outputFile = resolve(root, 'shard.jsonl');
  const reporter = new ShardProgressReporter({ outputFile });
  const testCase = { id: 'synthetic-id', location: { file: resolve(root, 'examples/slow.spec.ts'), line: 12 } };
  const initial = { retry: 0, workerIndex: 2, startTime: new Date('2026-01-01T00:00:01Z') };
  const retry = { retry: 1, workerIndex: 3, startTime: new Date('2026-01-01T00:00:02Z') };
  const records = () => readFileSync(outputFile, 'utf8').trimEnd().split('\n').map(JSON.parse);
  const identity = { id: 'synthetic-id', file: 'examples/slow.spec.ts', line: 12 };

  reporter.onBegin({ rootDir: root }, { allTests: () => [testCase] });
  reporter.onTestBegin(testCase, initial);
  reporter.onTestEnd(testCase, { ...initial, status: 'failed', duration: 203 });
  reporter.onTestBegin(testCase, retry);
  assert.deepEqual(records(), [
    { event: 'run-start', selected: 1 },
    { event: 'attempt-start', ...identity, retry: 0, worker: 2, startedAt: '2026-01-01T00:00:01.000Z' },
    {
      event: 'attempt-end',
      ...identity,
      retry: 0,
      worker: 2,
      startedAt: '2026-01-01T00:00:01.000Z',
      status: 'failed',
      durationMs: 203,
    },
    { event: 'attempt-start', ...identity, retry: 1, worker: 3, startedAt: '2026-01-01T00:00:02.000Z' },
  ]);
  reporter.onTestEnd(testCase, { ...retry, status: 'passed', duration: 96 });
  reporter.onEnd({ status: 'passed', duration: 409 });
  assert.deepEqual(records().at(-1), { event: 'run-end', status: 'passed', durationMs: 409 });
});

test('HS2-H9TT1R records only the first usable in-root failure location', (context) => {
  const { root } = fixture([]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const outputFile = resolve(root, 'shard.jsonl');
  const reporter = new ShardProgressReporter({ outputFile });
  const file = resolve(root, 'nested/assertions.spec.ts');
  const testCase = { id: 'synthetic-id', location: { file, line: 4 } };
  const attempt = { retry: 0, workerIndex: 1, startTime: new Date('2026-01-01T00:00:00Z'), duration: 11 };
  const errors = [
    { location: { file: resolve(root, '../outside.ts'), line: 2 }, message: 'synthetic-private-marker' },
    { location: { file, line: 0 } },
    { location: { file: 'relative.ts', line: 2 } },
    {
      location: { file, line: 23, column: 8 },
      message: 'synthetic-private-marker',
      snippet: 'synthetic-private-marker',
      stack: 'synthetic-private-marker',
    },
    { location: { file, line: 26 } },
  ];

  reporter.onBegin({ rootDir: root }, { allTests: () => [testCase] });
  reporter.onTestEnd(testCase, { ...attempt, status: 'timedOut', errors });
  reporter.onTestEnd(testCase, { ...attempt, retry: 1, status: 'passed', errors });
  const output = readFileSync(outputFile, 'utf8');
  const [, failed, passed] = output.trimEnd().split('\n').map(JSON.parse);
  assert.deepEqual(failed.failureLocation, { file: 'nested/assertions.spec.ts', line: 23 });
  assert.equal(failed.line, 4);
  assert.equal(passed.failureLocation, undefined);
  assert.doesNotMatch(output, /synthetic-private-marker|outside\.ts|relative\.ts/);
});

test('HS2-SZ9NE2 gives each local reporter a separate private append-only timeline', (context) => {
  const { root } = fixture([]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const directory = resolve(root, 'new-output');
  const fixedFile = resolve(root, 'fixed-shard.jsonl');
  const suite = { allTests: () => [] };
  const config = { rootDir: root };
  const first = new ShardProgressReporter({ outputDirectory: directory, outputFile: fixedFile });
  const second = new ShardProgressReporter({ outputDirectory: directory });
  assert.equal(existsSync(directory), false);
  first.onBegin(config, suite);
  const [firstRun] = readdirSync(directory);
  const firstFile = resolve(directory, firstRun, 'progress.jsonl');
  const initial = readFileSync(firstFile, 'utf8');
  second.onBegin(config, suite);
  second.onEnd({ status: 'failed', duration: 102 });
  assert.equal(readFileSync(firstFile, 'utf8'), initial);
  first.onEnd({ status: 'passed', duration: 201 });

  const runs = readdirSync(directory);
  assert.equal(runs.length, 2);
  assert.equal(existsSync(fixedFile), false);
  const statuses = runs.map((run) => {
    const path = resolve(directory, run);
    const file = resolve(path, 'progress.jsonl');
    if (process.platform !== 'win32') {
      assert.equal(statSync(path).mode & 0o777, 0o700);
      assert.equal(statSync(file).mode & 0o777, 0o600);
    }
    const [start, end] = readFileSync(file, 'utf8').trimEnd().split('\n').map(JSON.parse);
    assert.deepEqual(start, { event: 'run-start', selected: 0 });
    return end.status;
  });
  assert.deepEqual(statuses.sort(), ['failed', 'passed']);
});

test('HS2-BQ86NN uploads each progress file separately from blob report merging', () => {
  const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  assert.match(workflow, /--reporter=blob,\.\.\/\.\.\/scripts\/playwright-shard-progress\.mjs/);
  assert.match(workflow, /name: Upload the shard's incremental progress\s+if: always\(\)/);
  assert.match(workflow, /name: playwright-progress-\$\{\{ matrix\.shard \}\}/);
  assert.match(workflow, /pattern: playwright-blob-\*/);
});
