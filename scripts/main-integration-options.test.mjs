import assert from 'node:assert/strict';
import test from 'node:test';
import { parseMainPushArgs } from './main-integration-options.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-FGNNZP only enables a journal on the exact ordinary origin smoke push', ROOT_TEST_OPTIONS, () => {
  const identity = ['--integrator-id', 'integrator', '--integrator-session', 'generation', '--assignment', 'op'];
  const smoke = ['--gate-arg', '--smoke'];
  const base = ['--gate-arg', '--base', '--gate-arg', 'a'.repeat(40)];
  const review = ['--batch-journal', 'review.json'];
  assert.equal(parseMainPushArgs([...identity, ...review, ...smoke, ...base]).batchJournal, 'review.json');
  for (const args of [
    [...identity, ...review, ...smoke],
    [...identity, ...review, ...base],
    [...review, ...smoke, ...base],
    ['alternate', ...identity, ...review, ...smoke, ...base],
    ['--staged', ...identity, ...review, ...smoke, ...base],
  ]) assert.throws(() => parseMainPushArgs(args), /--batch-journal requires/);
});

test('HS2-Q390N2 explicit test override is standalone only', ROOT_TEST_OPTIONS, () => {
  assert.equal(parseMainPushArgs(['--standalone', '--skip-tests']).skipTests, true);
  assert.equal(parseMainPushArgs(['--standalone']).skipTests, false);
  assert.throws(() => parseMainPushArgs(['--skip-tests']), /requires --standalone/);
  assert.throws(
    () => parseMainPushArgs(['--standalone', '--skip-tests', '--gate-arg', '--ticket', '--gate-arg', 'HS2-Q390N2']),
    /cannot be combined with gate options/,
  );
});

test('HS2-BND42N freezes one named remote and main target', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseMainPushArgs([]).remote, 'origin');
  assert.deepEqual(parseMainPushArgs(['--atomic', 'origin', 'HEAD:main']).target, 'refs/heads/main');
  assert.deepEqual(parseMainPushArgs(['origin', 'main']).source, 'main');
  assert.deepEqual(parseMainPushArgs(['origin', 'main:refs/heads/main', '--porcelain']).gitFlags, ['--porcelain']);
});

test('HS2-RZ7DB9 completion intent requires one qualified serial main gate', ROOT_TEST_OPTIONS, () => {
  const intent = ['--completion-intent', 'reviewed.json'];
  const gate = ['--gate-arg', '--ticket', '--gate-arg', 'local:01M80000000000000000000000'];
  assert.equal(parseMainPushArgs([]).completionIntent, null);
  assert.equal(parseMainPushArgs([...intent, ...gate]).completionIntent, 'reviewed.json');
  for (const args of [
    intent,
    [...intent, ...intent, ...gate],
    [...intent, '--standalone', '--skip-tests'],
    [...intent, '--gate-arg', '--smoke'],
    [...intent, '--gate-arg', '--ticket', '--gate-arg', 'HS2-RZ7DB9'],
    [...intent, ...gate, 'other'],
    [...intent, ...gate, '--staged', '--integrator-id', 'owner', '--integrator-session', 'generation'],
  ])
    assert.throws(() => parseMainPushArgs(args), /--completion-intent/);
});

test('HS2-BND42N forwards only analyzed gate options and exact pool identity', ROOT_TEST_OPTIONS, () => {
  const parsed = parseMainPushArgs([
    '--integrator-id',
    'owner',
    '--integrator-session',
    'generation',
    '--assignment',
    'handoff',
    '--gate-arg',
    '--ticket',
    '--gate-arg',
    'HS2-BND42N',
    '--gate-arg',
    '--full',
  ]);
  assert.deepEqual(parsed.identity, { id: 'owner', session: 'generation' });
  assert.deepEqual(parsed.gateArgs, ['--ticket', 'HS2-BND42N', '--full']);
  assert.equal(parsed.assignment, 'handoff');
});

test('HS2-BND42N rejects force, deletion, URL, arbitrary ref and receipt bypass', ROOT_TEST_OPTIONS, () => {
  for (const args of [
    ['--force'],
    ['--delete'],
    ['--all'],
    ['--mirror'],
    ['--dry-run'],
    ['https://example.invalid/repo'],
    ['origin', ':main'],
    ['origin', 'HEAD:other'],
    ['origin', 'other:main'],
    ['origin', 'HEAD:main', 'other:main'],
    ['--source', 'HEAD', 'origin', 'main'],
    ['--assignment', 'handoff'],
    ['--integrator-id', 'owner'],
    ['--standalone', '--integrator-id', 'owner', '--integrator-session', 'gen'],
    ['--gate-arg', '--plan'],
    ['--gate-arg', '--verify'],
    ['--gate-arg', '--ticket'],
    ['--gate-arg', '--ticket', '--gate-arg', 'one', '--gate-arg', '--ticket', '--gate-arg', 'two'],
  ])
    assert.throws(() => parseMainPushArgs(args), args.join(' '));
});

test('HS2-XAPR6V host-only receipt selection is limited to ordinary main publication', ROOT_TEST_OPTIONS, () => {
  const hostOnly = ['--gate-arg=--host-only'];
  assert.deepEqual(parseMainPushArgs([...hostOnly, '--gate-arg=--full']).gateArgs, ['--host-only', '--full']);
  const identity = ['--integrator-id', 'owner', '--integrator-session', 'generation'];
  for (const args of [
    [...hostOnly, ...hostOnly],
    [...hostOnly, '--gate-arg=--smoke'],
    [...hostOnly, '--gate-arg=--budget', '--gate-arg=10m'],
    [...hostOnly, '--standalone', '--skip-tests'],
    [...hostOnly, ...identity, '--staged'],
    [...hostOnly, ...identity, '--promote', 'a'.repeat(40)],
  ]) {
    assert.throws(
      () => parseMainPushArgs(args),
      /Duplicate gate option|cannot be combined|ordinary main|runs no local gate/,
    );
  }
});

test('HS2-9G0M3V a batch push names every member, its phase tickets and only the smoke gate', ROOT_TEST_OPTIONS, () => {
  const identity = ['--integrator-id', 'owner', '--integrator-session', 'generation'];
  const parsed = parseMainPushArgs([
    ...identity,
    '--assignment',
    'op-1',
    '--assignment',
    'op-2',
    '--phase-ticket',
    'HS2-AAA111',
    '--phase-ticket',
    'HS2-BBB222',
    '--gate-arg',
    '--smoke',
  ]);
  assert.deepEqual(parsed.assignments, ['op-1', 'op-2']);
  assert.equal(parsed.assignment, 'op-1');
  assert.deepEqual(parsed.phaseTickets, ['HS2-AAA111', 'HS2-BBB222']);
  assert.deepEqual(parsed.gateArgs, ['--smoke']);
  assert.deepEqual(parseMainPushArgs([...identity, '--assignment', 'op-1']).assignments, ['op-1']);
  for (const args of [
    [...identity, '--assignment', 'op-1', '--assignment', 'op-2'],
    [...identity, '--assignment', 'op-1', '--assignment', 'op-1', '--gate-arg', '--smoke'],
    ['--phase-ticket', 'HS2-AAA111'],
    ['--gate-arg', '--smoke', '--gate-arg', '--full'],
    ['--gate-arg', '--smoke', '--gate-arg', '--ticket', '--gate-arg', 'HS2-AAA111'],
    ['--gate-arg', '--smoke', '--gate-arg', '--t2-stage', '--gate-arg', '.::cargo lint'],
    ['--gate-arg', '--smoke', '--gate-arg', '--smoke'],
  ])
    assert.throws(() => parseMainPushArgs(args), args.join(' '));
});

test('HS2-GT57BQ staged and promote pushes name the integration branch or one exact SHA', ROOT_TEST_OPTIONS, () => {
  const identity = ['--integrator-id', 'i', '--integrator-session', 'g'];
  const staged = parseMainPushArgs(['--staged', ...identity, '--gate-arg', '--smoke']);
  assert.equal(staged.mode, 'staged');
  assert.equal(staged.target, 'refs/heads/integration');
  assert.equal(
    parseMainPushArgs(['--staged', '--staging-branch', 'staging/ci', ...identity]).target,
    'refs/heads/staging/ci',
  );
  for (const branch of ['main', 'HEAD', 'a..b', 'x/', 'x.lock', '-x', 'a//b'])
    assert.throws(() => parseMainPushArgs(['--staged', '--staging-branch', branch, ...identity]), /Invalid staging/);
  assert.throws(() => parseMainPushArgs(['--staging-branch', 'integration', ...identity]), /requires --staged/);
  assert.throws(() => parseMainPushArgs(['--staged', 'origin', 'HEAD:main', ...identity]), /omit the refspec/);
  assert.throws(() => parseMainPushArgs(['--staged']), /requires integrator identity/);
  const sha = 'A'.repeat(40);
  const promote = parseMainPushArgs(['--promote', sha, ...identity]);
  assert.deepEqual([promote.mode, promote.source, promote.target], ['promote', 'a'.repeat(40), 'refs/heads/main']);
  assert.throws(() => parseMainPushArgs(['--promote', 'abc', ...identity]), /full green staged SHA/);
  assert.throws(() => parseMainPushArgs(['--promote', sha, '--staged', ...identity]), /cannot be combined/);
  assert.throws(() => parseMainPushArgs(['--promote', sha, '--gate-arg', '--smoke', ...identity]), /no local gate/);
  assert.throws(() => parseMainPushArgs(['--promote', sha, '--assignment', 'op', ...identity]), /moves no assignment/);
  assert.throws(() => parseMainPushArgs(['--promote', sha, '--source', 'HEAD', ...identity]), /omit --source/);
  assert.throws(() => parseMainPushArgs(['--promote', sha]), /requires integrator identity/);
});
