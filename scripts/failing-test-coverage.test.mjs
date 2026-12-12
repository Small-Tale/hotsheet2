// HS2-WJFE7P: per-test coverage of a red run's failing Rust tests.
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import { DEFAULT_LIMIT, commands, junitFailures, main, parseArgs, relabel } from './failing-test-coverage.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

// The shape nextest writes (synthetic crate, binary and test names).
const JUNIT = `<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="5" failures="3" errors="1">
  <testsuite name="synthetic-core" tests="2" failures="1">
    <testcase name="store::tests::keeps_order" classname="synthetic-core" timestamp="t" time="0.01"></testcase>
    <testcase name="store::tests::rejects_gap" classname="synthetic-core" timestamp="t" time="0.02">
      <failure type="test failure">thread panicked</failure>
      <system-out>out</system-out>
    </testcase>
  </testsuite>
  <testsuite name="synthetic-server::http" tests="3" failures="2">
    <testcase name="routes::answers_health" classname="synthetic-server::http" time="0.5"/>
    <testcase name="routes::refuses_stale" classname="synthetic-server::http" time="0.4"><failure/></testcase>
    <testcase name="routes::refuses_stale" classname="synthetic-server::http" time="0.4"><failure/></testcase>
    <testcase name="weird name" classname="synthetic-server::http" time="0.1"><failure/></testcase>
    <testcase name="routes::times_out" classname="synthetic-server::bin/worker" time="600"><error type="timeout"/></testcase>
  </testsuite>
</testsuites>`;

// \`cargo llvm-cov report --lcov\` output: records with an empty test name.
const REPORT = `TN:
SF:/runner/work/repo/crates/synthetic-core/src/store.rs
DA:1,3
DA:2,0
end_of_record
TN:
SF:/home/runner/.cargo/registry/src/dep/lib.rs
DA:9,1
end_of_record
`;

test('HS2-WJFE7P junitFailures lists failed and errored tests once, bounded, and skips unusable ids', ROOT_TEST_OPTIONS, () => {
  const { failures, skipped } = junitFailures(JUNIT);
  assert.deepEqual(failures, [
    { binaryId: 'synthetic-core', name: 'store::tests::rejects_gap' },
    { binaryId: 'synthetic-server::http', name: 'routes::refuses_stale' },
    { binaryId: 'synthetic-server::bin/worker', name: 'routes::times_out' },
  ]);
  // The name with a space cannot be put in a filter expression.
  assert.equal(skipped, 1);
  const bounded = junitFailures(JUNIT, 2);
  assert.equal(bounded.failures.length, 2);
  assert.equal(bounded.skipped, 2);
  assert.deepEqual(junitFailures('<testsuites/>'), { failures: [], skipped: 0 });
  assert.equal(DEFAULT_LIMIT, 5);
});

test('HS2-WJFE7P relabel names every record after the test and drops blank lines', ROOT_TEST_OPTIONS, () => {
  const labeled = relabel(REPORT, 'store::tests::rejects_gap');
  assert.equal(
    labeled,
    [
      'TN:store::tests::rejects_gap',
      'SF:/runner/work/repo/crates/synthetic-core/src/store.rs',
      'DA:1,3',
      'DA:2,0',
      'end_of_record',
      'TN:store::tests::rejects_gap',
      'SF:/home/runner/.cargo/registry/src/dep/lib.rs',
      'DA:9,1',
      'end_of_record',
      '',
    ].join('\n'),
  );
  // A report without TN lines is labelled too; an empty one stays empty.
  assert.match(relabel('SF:a.rs\nDA:1,1\nend_of_record\n', 'x'), /^TN:x\nSF:a\.rs/);
  assert.equal(relabel('', 'x'), '');
});

test('HS2-WJFE7P commands rerun one test against the existing build, behind the wrapper', ROOT_TEST_OPTIONS, () => {
  const plan = commands({ binaryId: 'synthetic-server::http', name: 'routes::refuses_stale' }, 'out.lcov', [
    'wrap',
    '--',
  ]);
  assert.deepEqual(
    plan.map((entry) => [entry.step, entry.required]),
    [
      ['clean', true],
      ['test', false],
      ['report', true],
    ],
  );
  assert.deepEqual(plan[0].argv, ['cargo', 'llvm-cov', 'clean', '--profraw-only']);
  assert.deepEqual(plan[1].argv.slice(0, 4), ['wrap', '--', 'cargo', 'llvm-cov']);
  assert.equal(plan[2].argv[0], 'cargo');
  assert.deepEqual(plan[1].argv.slice(-2), ['-E', 'binary_id(synthetic-server::http) & test(=routes::refuses_stale)']);
  assert.ok(plan[1].argv.includes('--no-report') && plan[1].argv.includes('--all-features'));
  assert.deepEqual(plan[2].argv.slice(-4), ['report', '--lcov', '--output-path', 'out.lcov']);
});

test('HS2-WJFE7P parseArgs requires the report paths and keeps the wrapper words', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(
    parseArgs(['--junit', 'j.xml', '--out', 'o.lcov', '--limit', '3', '--', 'dbus-run-session', '--', 'x']),
    {
      junit: 'j.xml',
      out: 'o.lcov',
      limit: 3,
      prefix: ['dbus-run-session', '--', 'x'],
    },
  );
  assert.throws(() => parseArgs(['--junit', 'j.xml']), /required/);
  assert.throws(() => parseArgs(['--junit', 'j', '--out', 'o', '--limit', '0']), /positive integer/);
  assert.throws(() => parseArgs(['--what']), /unknown argument/);
});

test('HS2-WJFE7P main writes labelled coverage per failed test and reports failed steps', ROOT_TEST_OPTIONS, () => {
  const calls = [];
  const written = {};
  let reportFor = null;
  const run = (argv) => {
    calls.push(argv.join(' '));
    if (argv.includes('nextest')) {
      reportFor = argv.at(-1);
      // The first rerun fails again; the second passes as a flake.
      return { status: reportFor.includes('rejects_gap') ? 100 : 0 };
    }
    // The third test's report cannot be produced.
    if (argv.includes('report') && reportFor.includes('times_out')) return { status: 1 };
    return { status: 0 };
  };
  const readFile = (path) => (path.endsWith('junit.xml') ? JUNIT : REPORT);
  const logs = [];
  const scratch = mkdtempSync(join(tmpdir(), 'hs2-wjfe7p-'));
  const junit = join(scratch, 'junit.xml');
  writeFileSync(junit, JUNIT);
  const summary = main(['--junit', junit, '--out', 'failing.lcov'], {
    run,
    readFile,
    writeFile: (path, text) => (written[path] = text),
    log: (line) => logs.push(line),
  });
  assert.deepEqual(
    summary.tests.map((entry) => [entry.name, entry.rerun, entry.outcome, entry.records]),
    [
      ['store::tests::rejects_gap', 'failed', 'covered', 2],
      ['routes::refuses_stale', 'passed', 'covered', 2],
      ['routes::times_out', 'passed', 'report_failed', 0],
    ],
  );
  assert.equal(summary.skipped, 1);
  const lcov = written['failing.lcov'];
  assert.equal((lcov.match(/^TN:store::tests::rejects_gap$/gm) ?? []).length, 2);
  assert.equal((lcov.match(/^TN:routes::refuses_stale$/gm) ?? []).length, 2);
  assert.ok(!lcov.includes('times_out'));
  // Each test starts from no profiles.
  assert.equal(calls.filter((line) => line.endsWith('clean --profraw-only')).length, 3);
  assert.deepEqual(JSON.parse(logs.at(-1)).tests.length, 3);
  rmSync(scratch, { recursive: true, force: true });
});

test('HS2-WJFE7P main without a JUnit report writes nothing', ROOT_TEST_OPTIONS, () => {
  const written = {};
  const summary = main(['--junit', 'no-such-junit.xml', '--out', 'o.lcov'], {
    run: () => assert.fail('nothing runs'),
    writeFile: (path, text) => (written[path] = text),
    log: () => {},
  });
  assert.equal(summary.reason, 'junit_missing');
  assert.deepEqual(written, {});
});
