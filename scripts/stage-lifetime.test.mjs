import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';
import {
  ownedCohort,
  parseProcessTable,
  parseStageOwnerArguments,
  runOwnedStage,
  STAGE_STOP_GRACE_MS,
  stopCohort,
} from './stage-lifetime.mjs';

const posix = process.platform !== 'win32';
const row = (pid, ppid, pgid) => ({ pid, ppid, pgid });

test('HS2-CTMGXP owner arguments keep the stage argv and a bounded grace', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseStageOwnerArguments(['--', 'zsh', '-ic', 'echo -- done']), {
    graceMs: STAGE_STOP_GRACE_MS,
    program: 'zsh',
    args: ['-ic', 'echo -- done'],
  });
  assert.equal(parseStageOwnerArguments(['--grace-ms', '0', '--', 'true']).graceMs, 0);
  assert.throws(() => parseStageOwnerArguments(['zsh']), /Usage/);
  assert.throws(() => parseStageOwnerArguments(['--']), /Usage/);
  assert.throws(() => parseStageOwnerArguments(['--grace-ms', '-1', '--', 'true']), /non-negative/);
  assert.throws(() => parseStageOwnerArguments(['--grace-ms', 'soon', '--', 'true']), /non-negative/);
  assert.throws(() => parseStageOwnerArguments(['--detach', '--', 'true']), /Unknown/);
});

test('HS2-CTMGXP process table parsing keeps only complete numeric rows', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseProcessTable('  10     1    10\n 11 10 11\n\nPID PPID PGID\n12 11\n 13 x 13\n'), [
    row(10, 1, 10),
    row(11, 10, 11),
  ]);
});

test('HS2-CTMGXP the owned cohort follows ancestry and groups a descendant leads', ROOT_TEST_OPTIONS, () => {
  // 50 is the gate in group 50, 60 the owner in the gate's group; 70 the interactive stage shell in
  // its own group, 71 its stage, 72 a stage child that started its own session, 73 a member of 72's
  // group whose parent already left, 80 an unrelated process sharing the owner's (gate's) group,
  // 90 an unrelated process in an unrelated group, 99 the `ps` helper.
  const table = [
    row(1, 0, 1),
    row(50, 1, 50),
    row(60, 50, 50),
    row(70, 60, 70),
    row(71, 70, 70),
    row(72, 71, 72),
    row(73, 1, 72),
    row(80, 50, 50),
    row(90, 1, 90),
    row(99, 60, 50),
  ];
  const first = ownedCohort(table, 60, undefined, [99]);
  assert.deepEqual(first.live, [70, 71, 72, 73]);
  assert.deepEqual([...first.groups].sort(), [70, 72]);
  assert.equal(first.known.get(71), 70);

  // The shell exited and its stage was reparented: the recording and owned group keep it owned.
  const later = ownedCohort([row(1, 0, 1), row(50, 1, 50), row(60, 50, 50), row(71, 1, 70), row(90, 1, 90)], 60, first);
  assert.deepEqual(later.live, [71]);

  // A recorded pid reused by an unrelated process in another group is never owned.
  const reused = ownedCohort([row(60, 50, 50), row(71, 1, 90), row(90, 1, 90)], 60, {
    known: new Map([[71, 70]]),
    groups: new Set(),
  });
  assert.deepEqual(reused.live, []);

  // Descendants that stay in the owner's group are owned by ancestry, but that group never is.
  const sameGroup = ownedCohort([row(50, 1, 50), row(60, 50, 50), row(61, 60, 50), row(80, 50, 50)], 60);
  assert.deepEqual(sameGroup.live, [61]);
  assert.deepEqual([...sameGroup.groups], []);

  // Empty, then refilled: nothing owned, then a new stage tree.
  assert.deepEqual(ownedCohort([row(60, 50, 50)], 60).live, []);
  assert.deepEqual(ownedCohort([row(60, 50, 50), row(64, 60, 64), row(65, 64, 64)], 60).live, [64, 65]);
});

test('HS2-CTMGXP stopping freezes top-down, terminates, then kills survivors and owned groups', ROOT_TEST_OPTIONS, async () => {
  let clock = 0;
  const alive = new Map([
    [60, row(60, 50, 50)],
    [70, row(70, 60, 70)],
    [71, row(71, 70, 70)],
    [72, row(72, 71, 72)],
  ]);
  const signals = [];
  const kill = (pid, signal) => {
    signals.push([pid, signal]);
    // 70 and 71 honour TERM once resumed; 72 is stubborn until KILL.
    if (signal === 'SIGCONT' && pid !== 72) alive.delete(pid);
    if (signal === 'SIGKILL') alive.delete(Math.abs(pid));
  };
  const result = await stopCohort({
    ownerPid: 60,
    graceMs: 200,
    readTable: () => ({ table: [...alive.values()], helper: 98 }),
    kill,
    sleep: async (ms) => {
      clock += ms;
    },
    now: () => clock,
  });
  assert.deepEqual(result.killed, [72]);
  const stops = signals.filter(([, signal]) => signal === 'SIGSTOP').map(([pid]) => pid);
  assert.deepEqual(stops, [70, 71, 72]);
  const firstTerm = signals.findIndex(([, signal]) => signal === 'SIGTERM');
  assert.ok(firstTerm > signals.findLastIndex(([, signal]) => signal === 'SIGSTOP'));
  assert.deepEqual(
    signals.filter(([, signal]) => signal === 'SIGTERM').map(([pid]) => pid),
    [70, 71, 72],
    'each owned pid is terminated once',
  );
  assert.ok(signals.some(([pid, signal]) => pid === -72 && signal === 'SIGKILL'));
  assert.ok(signals.some(([pid, signal]) => pid === -70 && signal === 'SIGKILL'));
  assert.ok(!signals.some(([pid]) => pid === 60 || pid === -50 || pid === 50), 'the owner and its group are spared');

  // Nothing owned: no signals at all.
  const quiet = [];
  await stopCohort({
    ownerPid: 60,
    graceMs: 100,
    readTable: () => ({ table: [row(60, 50, 50)] }),
    kill: (...call) => quiet.push(call),
    sleep: async () => {},
    now: () => 0,
  });
  assert.deepEqual(quiet, []);
});

test('HS2-CTMGXP owned stages keep exit status, terminating signal and launch errors', { ...ROOT_TEST_OPTIONS, skip: !posix }, () => {
  const ok = runOwnedStage('sh', ['-c', 'exit 0'], { encoding: 'utf8' });
  assert.equal(ok.status, 0);
  const failed = runOwnedStage('sh', ['-c', 'exit 29'], {});
  assert.equal(failed.status, 29);
  assert.equal(failed.signal, null);
  const signalled = runOwnedStage('sh', ['-c', 'kill -TERM $$'], {});
  assert.equal(signalled.status, null);
  assert.equal(signalled.signal, 'SIGTERM');
  const missing = runOwnedStage('hs2-ctmgxp-missing-program', [], {});
  assert.equal(missing.status, null);
  assert.equal(missing.error.code, 'ENOENT');

  // Ordinary input, output, environment and working directory reach the stage unchanged.
  const dir = mkdtempSync(join(tmpdir(), 'hs2-ctmgxp-io-'));
  try {
    const result = spawnSync(
      process.execPath,
      [
        '--input-type=module',
        '-e',
        `import { runOwnedStage } from ${JSON.stringify(new URL('./stage-lifetime.mjs', import.meta.url).href)};
         const r = runOwnedStage('sh', ['-c', 'read line; echo "out:$line:$HS2_CTMGXP:$(pwd -P)"; echo err >&2; [ -e /dev/fd/3 ] && [ ! -s /dev/fd/3 ] && echo fd3-null'], { cwd: process.argv[1], env: { ...process.env, HS2_CTMGXP: 'env' } });
         process.exitCode = r.status;`,
        dir,
      ],
      { input: 'typed\n', encoding: 'utf8' },
    );
    assert.equal(result.status, 0, result.stderr);
    const real = spawnSync('pwd', ['-P'], { cwd: dir, encoding: 'utf8' }).stdout.trim();
    assert.equal(result.stdout, `out:typed:env:${real}\nfd3-null\n`);
    assert.equal(result.stderr, 'err\n');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('HS2-CTMGXP a stage that leaves a background process does not hold the gate', { ...ROOT_TEST_OPTIONS, skip: !posix }, () => {
  const dir = mkdtempSync(join(tmpdir(), 'hs2-ctmgxp-daemon-'));
  const pidFile = join(dir, 'daemon.pid');
  try {
    const started = Date.now();
    const result = runOwnedStage('sh', ['-c', `sleep 30 >/dev/null 2>&1 </dev/null & echo $! > ${pidFile}`], {});
    assert.equal(result.status, 0);
    assert.ok(Date.now() - started < 10_000, 'the gate waited for the background process');
  } finally {
    try {
      process.kill(Number(readFileSync(pidFile, 'utf8')), 'SIGKILL');
    } catch {
      /* Already gone. */
    }
    rmSync(dir, { recursive: true, force: true });
  }
});
