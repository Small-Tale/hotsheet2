import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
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
import { fileURLToPath } from 'node:url';

import ShardProgressReporter from './playwright-shard-progress.mjs';
import {
  assignShards,
  checkManifest,
  DRIFT_SPREAD_LIMIT,
  describable,
  describe,
  formatManifest,
  listedTests,
  matches,
  parseDescription,
  planShards,
  proveSelections,
  shardDrift,
  shardSelection,
  timingManifest,
  timingModel,
  UNMEASURED_LIMIT,
  verifyMergedReport,
} from './playwright-shard-plan.mjs';
import { manifestChanges, refreshTimings, selectRuns, timingSource } from './playwright-shard-timings-refresh.mjs';
import { verifyPlaywrightShards } from './verify-playwright-shards.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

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

test('HS2-BQ86NN accepts exactly five separate browser shard artifacts', ROOT_TEST_OPTIONS, (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4, 5]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const reports = ['report-1.zip', 'report-2.zip', 'report-3.zip', 'report-4.zip', 'report-5.zip'];
  assert.deepEqual(verifyPlaywrightShards(artifacts, destination, 5), reports);
  assert.deepEqual(readdirSync(destination).sort(), reports);
});

test('HS2-BQ86NN refuses the old four-shard set before merging', ROOT_TEST_OPTIONS, (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  assert.throws(() => verifyPlaywrightShards(artifacts, destination, 5), /expected.*playwright-blob-5/);
  assert.equal(existsSync(destination), false);
});

test('HS2-6CK09C refuses the observed odd-shard-only CI run before merging', ROOT_TEST_OPTIONS, (context) => {
  const { root, artifacts, destination } = fixture([1, 3]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  assert.throws(() => verifyPlaywrightShards(artifacts, destination, 4), /expected.*playwright-blob-2/);
  assert.equal(existsSync(destination), false);
});

test(
  'HS2-1G56ZD names never-run shards apart from test failures and still refuses them',
  ROOT_TEST_OPTIONS,
  (context) => {
    const { root, artifacts, destination } = fixture([1, 3]);
    context.after(() => rmSync(root, { recursive: true, force: true }));
    assert.throws(
      () => verifyPlaywrightShards(artifacts, destination, 4),
      (error) =>
        /^Incomplete browser shard reports: expected playwright-blob-1, playwright-blob-2, playwright-blob-3, playwright-blob-4; found playwright-blob-1, playwright-blob-3\. Shards 2, 4 uploaded no report/u.test(
          error.message,
        ) &&
        error.message.includes('no hosted runner was acquired') &&
        error.message.includes('This is not a test failure'),
    );
    assert.equal(existsSync(destination), false);
    const one = fixture([1, 2, 3]);
    context.after(() => rmSync(one.root, { recursive: true, force: true }));
    assert.throws(() => verifyPlaywrightShards(one.artifacts, one.destination, 4), /\. Shard 4 uploaded no report/u);
    const extra = fixture([1, 2, 3, 4, 5]);
    context.after(() => rmSync(extra.root, { recursive: true, force: true }));
    assert.throws(
      () => verifyPlaywrightShards(extra.artifacts, extra.destination, 4),
      (error) => /found .*playwright-blob-5\.$/u.test(error.message) && !error.message.includes('uploaded no report'),
    );
  },
);

test('HS2-6CK09C refuses a wrong or extra report inside a named shard', ROOT_TEST_OPTIONS, (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  writeFileSync(resolve(artifacts, 'playwright-blob-2', 'unexpected.zip'), 'synthetic');
  assert.throws(() => verifyPlaywrightShards(artifacts, destination, 4), /Invalid playwright-blob-2 artifact/);
  assert.equal(existsSync(destination), false);
});

test('HS2-ZZ17V8 accepts exactly six separate browser shard artifacts', ROOT_TEST_OPTIONS, (context) => {
  const { root, artifacts, destination } = fixture([1, 2, 3, 4, 5, 6]);
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const reports = [1, 2, 3, 4, 5, 6].map((shard) => `report-${shard}.zip`);
  assert.deepEqual(verifyPlaywrightShards(artifacts, destination, 6), reports);
  const fiveOnly = fixture([1, 2, 3, 4, 5]);
  context.after(() => rmSync(fiveOnly.root, { recursive: true, force: true }));
  assert.throws(() => verifyPlaywrightShards(fiveOnly.artifacts, fiveOnly.destination, 6), /playwright-blob-6/);
  assert.equal(existsSync(fiveOnly.destination), false);
});

test('HS2-ZZ17V8 keeps the workflow label, duration plan and preflight on the same six shards', ROOT_TEST_OPTIONS, () => {
  const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const localGate = readFileSync(new URL('./check-full.sh', import.meta.url), 'utf8');
  const gatePlan = readFileSync(new URL('./gate-plan.mjs', import.meta.url), 'utf8');
  assert.match(workflow, /shard: \[1, 2, 3, 4, 5, 6\]/);
  assert.match(workflow, /name: Full Playwright suite \(shard \$\{\{ matrix\.shard \}\}\/6\)/);
  // Playwright's count-based `--shard` is gone; each shard runs its duration-planned selection.
  // HS2-PSHGVZ: only the full suite's jobs; the required WebKit job's two halves (HS2-B0VRFA)
  // use it on purpose.
  const fullSuite = workflow.match(/\n {2}browser-full:[\s\S]*?(?=\n {2}[a-z][a-z-]*:)/u)?.[0] ?? '';
  assert.ok(fullSuite.includes('Full Playwright suite'), 'the browser-full job is found');
  assert.doesNotMatch(fullSuite, /--shard=/);
  assert.match(
    workflow,
    /playwright-shard-plan\.mjs plan --list "\$PLAYWRIGHT_JSON_OUTPUT_FILE" \\\n\s+--timings \.\.\/\.\.\/\.github\/playwright-shard-timings\.json --total 6 --shard \$\{\{ matrix\.shard \}\}/,
  );
  assert.match(workflow, /\$\{\{ steps\.plan\.outputs\.selection \}\} --fully-parallel --workers=2/);
  assert.match(workflow, /PLAYWRIGHT_BLOB_OUTPUT_NAME: report-\$\{\{ matrix\.shard \}\}\.zip/);
  assert.ok(
    workflow.indexOf('name: Run shard ${{ matrix.shard }} of the full suite') >
      workflow.indexOf('name: Plan shard ${{ matrix.shard }} by measured test duration'),
  );
  assert.ok(
    workflow.indexOf('name: Require every listed browser test exactly once') >
      workflow.indexOf('name: Merge the shard reports'),
  );
  assert.match(
    workflow,
    /playwright-shard-plan\.mjs verify --list "\$PLAYWRIGHT_JSON_OUTPUT_FILE" --report playwright-report\.json/,
  );
  assert.ok(
    workflow.indexOf('name: Require every browser shard report') >
      workflow.indexOf('name: Download the shard blob reports'),
  );
  assert.ok(
    workflow.indexOf('name: Merge the shard reports') > workflow.indexOf('name: Require every browser shard report'),
  );
  assert.match(
    workflow,
    /verify-playwright-shards\.mjs clients\/web\/all-blob-reports clients\/web\/verified-blob-reports 6/,
  );
  assert.doesNotMatch(workflow, /merge-multiple: true/);
  assert.match(workflow, /run: node --test scripts\/verify-playwright-shards\.test\.mjs/);
  assert.match(localGate, /node --test scripts\/verify-playwright-shards\.test\.mjs/);
  assert.match(gatePlan, /\.::node --test scripts\/verify-playwright-shards\.test\.mjs/);
});

test('HS2-BQ86NN keeps started and completed attempts readable before Playwright finalizes', ROOT_TEST_OPTIONS, (context) => {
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

test('HS2-H9TT1R records only the first usable in-root failure location', ROOT_TEST_OPTIONS, (context) => {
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

test('HS2-SZ9NE2 gives each local reporter a separate private append-only timeline', ROOT_TEST_OPTIONS, (context) => {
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

test('HS2-BQ86NN uploads each progress file separately from blob report merging', ROOT_TEST_OPTIONS, () => {
  const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  assert.match(workflow, /--reporter=blob,\.\.\/\.\.\/scripts\/playwright-shard-progress\.mjs/);
  assert.match(workflow, /name: Upload the shard's incremental progress\s+if: always\(\)/);
  assert.match(workflow, /name: playwright-progress-\$\{\{ matrix\.shard \}\}/);
  assert.match(workflow, /pattern: playwright-blob-\*/);
});

// HS2-ZZ17V8: duration-balanced shard plans. Synthetic Playwright list reports only.
function listReport(files) {
  const spec = (file, title, id) => ({ title, file, id, tests: [{ projectName: '', results: [] }] });
  return {
    suites: Object.entries(files).map(([file, entries]) => ({
      title: file,
      file,
      specs: entries
        .filter((entry) => typeof entry === 'string')
        .map((title, index) => spec(file, title, `${file}-${index}`)),
      suites: entries
        .filter((entry) => typeof entry !== 'string')
        .map((group) => ({
          title: group.describe,
          specs: group.tests.map((title) => spec(file, title, `${file}-${group.describe}-${title}`)),
        })),
    })),
  };
}
const manifestFor = (durations) => {
  const files = {};
  for (const [key, ms] of Object.entries(durations)) {
    const file = key.slice(0, key.indexOf('.spec.ts') + '.spec.ts'.length);
    (files[file] ??= {})[key] = ms;
  }
  return { version: 1, source: 'synthetic', files };
};
const shardOf = (plan, title) =>
  plan.shards.find((shard) => shard.units.some((unit) => unit.tests.some((test) => test.titlePath.at(-1) === title)))
    ?.index;

test('HS2-ZZ17V8 balances shards by measured duration rather than test count', ROOT_TEST_OPTIONS, () => {
  // Count-based sharding would give shard 1 both slow tests; duration balance separates them.
  const list = listReport({
    'a.spec.ts': ['slow one', 'slow two', 'quick one', 'quick two', 'quick three', 'quick four'],
  });
  const manifest = manifestFor({
    'a.spec.ts-0': 30_000,
    'a.spec.ts-1': 30_000,
    'a.spec.ts-2': 7_000,
    'a.spec.ts-3': 7_000,
    'a.spec.ts-4': 8_000,
    'a.spec.ts-5': 8_000,
  });
  const plan = planShards(list, manifest, 2);
  assert.notEqual(shardOf(plan, 'slow one'), shardOf(plan, 'slow two'));
  assert.deepEqual(
    plan.shards.map((shard) => shard.weightMs),
    [45_000, 45_000],
  );
  assert.deepEqual(plan.coverage, { measured: 6, estimated: 0 });
});

test('HS2-ZZ17V8 plans identically from the same list and runs every test exactly once', ROOT_TEST_OPTIONS, () => {
  const list = listReport({
    'b.spec.ts': ['one', 'two', { describe: 'group', tests: ['three', 'four'] }],
    'c.spec.ts': ['five', 'six', 'seven'],
  });
  const manifest = manifestFor({ 'b.spec.ts-0': 4_000, 'c.spec.ts-1': 9_000 });
  const first = planShards(list, manifest, 3);
  const second = planShards(structuredClone(list), structuredClone(manifest), 3);
  for (let shard = 1; shard <= 3; shard += 1)
    assert.deepEqual(shardSelection(first.shards, shard), shardSelection(second.shards, shard));
  assert.equal(proveSelections(first.tests, first.shards).size, 7);
  assert.deepEqual(first.coverage, { measured: 2, estimated: 5 });
  // Shards 1..N-1 name their tests; the last inverts every other shard's list.
  assert.equal(shardSelection(first.shards, 1).option, '--test-list');
  assert.equal(shardSelection(first.shards, 3).option, '--test-list-invert');
  assert.match(shardSelection(first.shards, 1).lines.join('\n'), /^(b|c)\.spec\.ts › /m);
  assert.throws(() => shardSelection(first.shards, 4), /outside 1\.\.3/);
});

test('HS2-ZZ17V8 estimates unmeasured tests from their file median, then the suite median', ROOT_TEST_OPTIONS, () => {
  const model = timingModel(
    manifestFor({ 'd.spec.ts-0': 2_000, 'd.spec.ts-1': 4_000, 'd.spec.ts-2': 30_000, 'e.spec.ts-0': 1_000 }),
  );
  assert.equal(model.weightMs({ file: 'd.spec.ts', id: 'd.spec.ts-1' }), 4_000);
  assert.equal(model.weightMs({ file: 'd.spec.ts', id: 'renamed' }), 4_000);
  assert.equal(model.weightMs({ file: 'new.spec.ts', id: 'new' }), 3_000);
  assert.deepEqual(model.coverage(), { measured: 1, estimated: 2 });
  assert.equal(timingModel(undefined).weightMs({ file: 'x', id: 'y' }), 10_000);
});

test('HS2-ZZ17V8 keeps prefix-matching tests together and leaves undescribable titles to the inverted shard', ROOT_TEST_OPTIONS, () => {
  // A test-list entry selects every test whose title path it prefixes: a test titled "group"
  // beside a describe "group" must share a shard. A title containing the delimiter cannot be named.
  const list = listReport({
    'f.spec.ts': ['group', 'Settings › Automation edits rules', 'alone', { describe: 'group', tests: ['inner'] }],
  });
  const manifest = manifestFor({ 'f.spec.ts-0': 20_000, 'f.spec.ts-1': 20_000, 'f.spec.ts-2': 20_000 });
  const plan = planShards(list, manifest, 3);
  assert.equal(shardOf(plan, 'group'), shardOf(plan, 'inner'));
  assert.equal(shardOf(plan, 'Settings › Automation edits rules'), 3);
  for (let shard = 1; shard <= 3; shard += 1)
    assert.doesNotMatch(shardSelection(plan.shards, shard).lines.join('\n'), /Automation edits rules/);
  assert.equal(proveSelections(plan.tests, plan.shards).size, 4);
  assert.equal(describable('f.spec.ts', [' padded']), false);
  assert.equal(describable('f.spec.ts', ['two\nlines']), false);
  assert.equal(describable('f.spec.ts:12', ['x']), false);
  assert.equal(describable('f.spec.ts', ['a > b']), true);
});

test('HS2-ZZ17V8 refuses a plan that would run a test twice', ROOT_TEST_OPTIONS, () => {
  const tests = listedTests(listReport({ 'g.spec.ts': ['one', 'two'] }));
  const unit = (test) => ({ lines: [describe(test)], tests: [test], weightMs: 1 });
  const valid = [
    { index: 1, units: [unit(tests[0]), unit(tests[1])] },
    { index: 2, units: [] },
  ];
  const both = [
    { index: 1, units: [unit(tests[0])] },
    { index: 2, units: [unit(tests[0])] },
    { index: 3, units: [] },
  ];
  assert.equal(proveSelections(tests, valid).size, 2);
  assert.throws(() => proveSelections(tests, both), /runs "g\.spec\.ts › one" in shards 1 and 2/);
  assert.ok(matches(parseDescription('g.spec.ts › one'), tests[0]));
  assert.ok(!matches(parseDescription('g.spec.ts › on'), tests[0]));
  assert.ok(matches(parseDescription('g.spec.ts > one'), tests[0]));
  assert.throws(() => assignShards([], 1), /at least two shards/);
  assert.throws(() => planShards({ suites: [] }, undefined, 2), /no tests/);
});

test('HS2-ZZ17V8 builds canonical timings from first attempts and rejects hand-edited ones', ROOT_TEST_OPTIONS, () => {
  const progress = [
    { event: 'attempt-end', id: 'z', file: 'b.spec.ts', retry: 0, status: 'passed', durationMs: 1_049 },
    { event: 'attempt-end', id: 'z', file: 'b.spec.ts', retry: 1, status: 'passed', durationMs: 90_000 },
    { event: 'attempt-start', id: 'a', file: 'a.spec.ts', retry: 0 },
    { event: 'attempt-end', id: 'a', file: 'a.spec.ts', retry: 0, status: 'timedOut', durationMs: 60_000 },
    { event: 'attempt-end', id: 'a', file: 'a.spec.ts', retry: 0, status: 'passed', durationMs: 5_000 },
    { event: 'attempt-end', id: 'a', file: 'a.spec.ts', retry: 0, status: 'passed', durationMs: 7_000 },
    { event: 'attempt-end', id: 'q', file: 'a.spec.ts', retry: 0, status: 'skipped', durationMs: 3 },
  ].map((record) => JSON.stringify(record));
  const manifest = timingManifest([progress.slice(0, 4).join('\n'), progress.slice(4).join('\n')], 'synthetic runs');
  assert.deepEqual(manifest, {
    version: 1,
    source: 'synthetic runs',
    files: { 'a.spec.ts': { a: 6_000, q: 100 }, 'b.spec.ts': { z: 1_000 } },
  });
  const text = formatManifest(manifest);
  assert.equal(checkManifest(text).files['a.spec.ts'].a, 6_000);
  assert.throws(() => checkManifest(text.replace('"q": 100', '"q": 0')), /Invalid duration/);
  assert.throws(() => checkManifest(JSON.stringify(manifest)), /generated form/);
  const reordered = formatManifest({
    ...manifest,
    files: { 'b.spec.ts': manifest.files['b.spec.ts'], 'a.spec.ts': manifest.files['a.spec.ts'] },
  });
  assert.throws(() => checkManifest(reordered), /generated form/);
});

test('HS2-P8N19Y manual timings keep complete records after an interrupted write', ROOT_TEST_OPTIONS, (context) => {
  const root = mkdtempSync(resolve(tmpdir(), 'hs2-shard-tail-'));
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const planner = fileURLToPath(new URL('./playwright-shard-plan.mjs', import.meta.url));
  const interrupted = resolve(root, 'interrupted.jsonl');
  const unterminated = resolve(root, 'unterminated.jsonl');
  const output = resolve(root, 'timings.json');
  const first = {
    event: 'attempt-end',
    file: 'synthetic.spec.ts',
    id: 'first',
    retry: 0,
    status: 'passed',
    durationMs: 1200,
  };
  const last = { ...first, id: 'last', durationMs: 700 };
  writeFileSync(interrupted, `${JSON.stringify(first)}\n{"event":"attempt-`);
  writeFileSync(unterminated, JSON.stringify(last));

  const result = spawnSync(process.execPath, [planner, 'timings', interrupted, unterminated, '--out', output], {
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /Skipped 1 incomplete final progress record/);
  assert.deepEqual(JSON.parse(readFileSync(output, 'utf8')).files, { 'synthetic.spec.ts': { first: 1200, last: 700 } });
});

test('HS2-P8N19Y rejects malformed complete rows and keeps automated timing input strict', ROOT_TEST_OPTIONS, (context) => {
  const root = mkdtempSync(resolve(tmpdir(), 'hs2-shard-tail-strict-'));
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const planner = fileURLToPath(new URL('./playwright-shard-plan.mjs', import.meta.url));
  const progress = resolve(root, 'progress.jsonl');
  const output = resolve(root, 'timings.json');
  const valid = JSON.stringify({
    event: 'attempt-end',
    file: 'synthetic.spec.ts',
    id: 'first',
    retry: 0,
    status: 'passed',
    durationMs: 1200,
  });
  const malformed = '{"event":"attempt-';
  assert.throws(() => timingManifest([`${valid}\n${malformed}`], 'strict'), SyntaxError);
  for (const content of [`${valid}\n${malformed}\n`, `${malformed}\n${valid}`]) {
    writeFileSync(progress, content);
    const result = spawnSync(process.execPath, [planner, 'timings', progress, '--out', output], { encoding: 'utf8' });
    assert.equal(result.status, 1);
    assert.match(result.stderr, /::error::/);
    assert.equal(existsSync(output), false);
  }
});

test('HS2-ZZ17V8 checks in canonical timings for the browser suite', ROOT_TEST_OPTIONS, () => {
  const text = readFileSync(new URL('../.github/playwright-shard-timings.json', import.meta.url), 'utf8');
  const manifest = checkManifest(text);
  const measured = Object.values(manifest.files).reduce((sum, tests) => sum + Object.keys(tests).length, 0);
  assert.ok(measured > 1_000, `only ${measured} measured browser tests`);
});

test('HS2-ZZ17V8 requires every listed test exactly once in the merged report', ROOT_TEST_OPTIONS, () => {
  const list = listReport({ 'h.spec.ts': ['one', 'two', { describe: 'group', tests: ['three'] }] });
  assert.equal(verifyMergedReport(list, list), 3);
  const missing = listReport({ 'h.spec.ts': ['one', { describe: 'group', tests: ['three'] }] });
  assert.throws(() => verifyMergedReport(list, missing), /1 listed browser tests are missing.*h\.spec\.ts › two/);
  const repeated = structuredClone(list);
  repeated.suites[0].specs[0].tests.push({ projectName: '', results: [] });
  assert.throws(() => verifyMergedReport(list, repeated), /ran in more than one shard.*h\.spec\.ts › one/);
  const extra = listReport({ 'h.spec.ts': ['one', 'two', 'four', { describe: 'group', tests: ['three'] }] });
  assert.throws(() => verifyMergedReport(list, extra), /1 merged-report tests were not in the list/);
});

// HS2-TZ98BM: routine timing refresh. Synthetic reports and a fake `gh`; no network.
const withResults = (report, resultsOf) => {
  const copy = structuredClone(report);
  const visit = (suite) => {
    for (const spec of suite.specs ?? []) for (const entry of spec.tests) entry.results = resultsOf(spec.title);
    for (const child of suite.suites ?? []) visit(child);
  };
  for (const file of copy.suites) visit(file);
  return copy;
};

test('HS2-TZ98BM reports measured shard drift and asks for a refresh only past its limits', ROOT_TEST_OPTIONS, () => {
  const list = listReport({ 'd.spec.ts': ['one', 'two', 'three', 'four'] });
  const manifest = manifestFor({
    'd.spec.ts-0': 10_000,
    'd.spec.ts-1': 10_000,
    'd.spec.ts-2': 10_000,
    'd.spec.ts-3': 10_000,
  });
  const steady = shardDrift(
    list,
    withResults(list, () => [{ retry: 0, duration: 10_000 }]),
    manifest,
    2,
  );
  assert.deepEqual(
    steady.rows.map((row) => [row.tests, row.plannedMs, row.actualMs, row.unreported]),
    [
      [2, 20_000, 20_000, 0],
      [2, 20_000, 20_000, 0],
    ],
  );
  assert.equal(steady.spread, 0);
  assert.deepEqual(steady.refresh, []);

  // 'one' slowed threefold and only its first attempt counts; 'four' reported no result.
  const plan = planShards(list, manifest, 2);
  assert.notEqual(shardOf(plan, 'one'), shardOf(plan, 'four'));
  const drifted = shardDrift(
    list,
    withResults(list, (title) => {
      if (title === 'one')
        return [
          { retry: 0, duration: 30_000 },
          { retry: 1, duration: 90_000 },
        ];
      return title === 'four' ? [] : [{ retry: 0, duration: 10_000 }];
    }),
    manifest,
    2,
  );
  const slow = drifted.rows[shardOf(plan, 'one') - 1];
  const other = drifted.rows[shardOf(plan, 'four') - 1];
  assert.deepEqual([slow.actualMs, slow.unreported], [40_000, 0]);
  assert.deepEqual([other.actualMs, other.unreported], [10_000, 1]);
  assert.equal(drifted.spread, 0.75);
  assert.ok(drifted.spread > DRIFT_SPREAD_LIMIT);
  assert.deepEqual(drifted.refresh, ['measured shard totals differ by 75% (limit 20%)']);

  const unmeasured = shardDrift(
    list,
    withResults(list, () => [{ retry: 0, duration: 10_000 }]),
    manifestFor({ 'd.spec.ts-0': 10_000, 'd.spec.ts-1': 10_000, 'd.spec.ts-2': 10_000 }),
    2,
  );
  assert.equal(unmeasured.unmeasured, 0.25);
  assert.equal(unmeasured.spread, 0);
  assert.deepEqual(unmeasured.refresh, ['25% of listed tests lack timings (limit 10%)']);
  assert.equal(UNMEASURED_LIMIT, 0.1);
});

test('HS2-TZ98BM selects the newest green main push runs and names them in ascending order', ROOT_TEST_OPTIONS, () => {
  const runs = [
    { databaseId: 30, conclusion: 'success', event: 'push', headBranch: 'main' },
    { databaseId: 50, conclusion: 'failure', event: 'push', headBranch: 'main' },
    { databaseId: 40, conclusion: 'success', event: 'pull_request', headBranch: 'main' },
    { databaseId: 45, conclusion: 'success', event: 'push', headBranch: 'integration' },
    { databaseId: 20, conclusion: 'success', event: 'push', headBranch: 'main' },
    { databaseId: 35, conclusion: 'success', event: 'push', headBranch: 'main' },
    { databaseId: 35, conclusion: 'success', event: 'push', headBranch: 'main' },
  ];
  assert.deepEqual(selectRuns(runs, 2), [35, 30]);
  assert.deepEqual(selectRuns(runs, 9), [35, 30, 20]);
  assert.equal(timingSource([35, 30, 20]), 'median first-attempt duration from main CI runs 20 30 35');
  // HS2-WKEN4X: main's Playwright shards now run only in dispatched full CI runs.
  assert.deepEqual(selectRuns([...runs, { databaseId: 60, conclusion: 'success', event: 'workflow_dispatch', headBranch: 'main' }, { databaseId: 70, conclusion: 'success', event: 'schedule', headBranch: 'main' }], 2), [60, 35]);
});

function fakeGh(progressByRun, listed) {
  const calls = [];
  const dirs = [];
  const gh = (args) => {
    calls.push(args.slice(0, 2).join(' '));
    if (args[0] === 'run' && args[1] === 'list') return JSON.stringify(listed);
    if (args[0] === 'run' && args[1] === 'download') {
      const dir = args[args.indexOf('-D') + 1];
      dirs.push(dir);
      const shards = progressByRun[Number(args[2])];
      if (!shards) throw new Error('no valid artifacts found to download');
      for (const [shard, records] of Object.entries(shards)) {
        mkdirSync(resolve(dir, `playwright-progress-${shard}`), { recursive: true });
        writeFileSync(
          resolve(dir, `playwright-progress-${shard}`, `playwright-progress-${shard}.jsonl`),
          records.map((record) => JSON.stringify(record)).join('\n'),
        );
      }
      return '';
    }
    throw new Error(`unexpected gh ${args.join(' ')}`);
  };
  return { gh, calls, dirs };
}

const attemptEnd = (id, durationMs, retry = 0) => ({
  event: 'attempt-end',
  id,
  file: 'e.spec.ts',
  retry,
  status: 'passed',
  durationMs,
});

test('HS2-TZ98BM refreshes timings deterministically from green runs and skips expired artifacts', ROOT_TEST_OPTIONS, () => {
  const progressByRun = {
    101: { 1: [attemptEnd('x', 4_000)], 2: [attemptEnd('y', 2_000), attemptEnd('y', 80_000, 1)] },
    102: { 1: [attemptEnd('x', 6_000), attemptEnd('y', 2_200)] },
    104: { 6: [attemptEnd('x', 5_000), attemptEnd('z', 900)] },
  };
  const listed = [101, 102, 103, 104].map((databaseId) => ({
    databaseId,
    conclusion: 'success',
    event: 'push',
    headBranch: 'main',
  }));
  const first = fakeGh(progressByRun, listed);
  const refreshed = refreshTimings({ gh: first.gh, count: 3, minimum: 3 });
  assert.deepEqual(refreshed.used, [104, 102, 101]);
  assert.deepEqual(refreshed.skipped, [103]);
  assert.deepEqual(refreshed.manifest, {
    version: 1,
    source: 'median first-attempt duration from main CI runs 101 102 104',
    files: { 'e.spec.ts': { x: 5_000, y: 2_100, z: 900 } },
  });
  assert.equal(first.calls[0], 'run list');
  assert.ok(first.dirs.length === 4 && first.dirs.every((dir) => !existsSync(dir)), 'temp downloads are removed');

  // The same runs, pinned in another order, give byte-identical checked-in output.
  const pinned = refreshTimings({ gh: fakeGh(progressByRun, []).gh, runIds: [101, 104, 102] });
  assert.equal(formatManifest(pinned.manifest), formatManifest(refreshed.manifest));
  assert.equal(checkManifest(formatManifest(pinned.manifest)).files['e.spec.ts'].y, 2_100);

  assert.throws(
    () => refreshTimings({ gh: fakeGh(progressByRun, []).gh, runIds: [101, 103] }),
    /Run 103 has no playwright-progress artifacts/,
  );
  assert.throws(
    () => refreshTimings({ gh: fakeGh(progressByRun, listed).gh, count: 5, minimum: 4 }),
    /Only 3 green main runs still have shard progress \(need 4\); skipped 103/,
  );
});

test('HS2-TZ98BM summarizes what a refresh changed', ROOT_TEST_OPTIONS, () => {
  const before = { version: 1, source: 'a', files: { 'a.spec.ts': { k: 1_000, m: 1_000, gone: 500 } } };
  const after = { version: 1, source: 'b', files: { 'a.spec.ts': { k: 1_200, m: 2_000, fresh: 700 } } };
  assert.deepEqual(manifestChanges(before, after), { added: 1, removed: 1, changed: 1, total: 3 });
  assert.deepEqual(manifestChanges(undefined, after), { added: 3, removed: 0, changed: 0, total: 3 });
});

test('HS2-TZ98BM runs the warning-only drift check after the merged-report coverage check', ROOT_TEST_OPTIONS, () => {
  const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  assert.ok(
    workflow.indexOf('name: Browser shard timing drift') >
      workflow.indexOf('name: Require every listed browser test exactly once'),
  );
  assert.match(
    workflow,
    /playwright-shard-plan\.mjs drift --list "\$\{\{ runner\.temp \}\}\/playwright-list\.json" \\\n\s+--report playwright-report\.json --timings \.\.\/\.\.\/\.github\/playwright-shard-timings\.json --total 6/,
  );
});
