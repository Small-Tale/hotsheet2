import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { verifyReviewedStagedAttempt, waitingCommit } from './ci-gate.mjs';
import {
  MARKER,
  attributionManifest,
  batchRun,
  ci,
  gateCommit,
  manifestNote,
  parseArgs,
  promote,
  reconcilePromoted,
  record,
  recover,
} from './integration-batch.mjs';
import { integrationRecordPath } from './integration-record.mjs';
import { inspectStagedBatchAnchor, produceStagedBatchAnchor } from './staged-batch-anchor.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const MAIN = 'b'.repeat(40);
const SOURCE_1 = '1'.repeat(40);
const SOURCE_2 = '2'.repeat(40);
const SHIP_1 = 'c'.repeat(40);

function batch(state = 'ci', extra = {}) {
  return {
    id: 'batch-1',
    integrator: 'integrator',
    generation: 'session',
    state,
    opened_at: 1,
    main_commit: MAIN,
    smoke_checks: ['cargo lint', 'npm run typecheck'],
    tickets: [
      {
        assignment: 'op-1',
        ticket: { connection_id: 'git-local', native_id: 'native-1' },
        slug: 'HS2-AAA111',
        source_commit: SOURCE_1,
        paths: ['src/a.rs', 'docs/a.md#heading:x'],
        shipping_commits: [SHIP_1],
      },
      {
        assignment: 'op-2',
        ticket: { connection_id: 'git-local', native_id: 'native-2' },
        slug: 'HS2-BBB222',
        source_commit: SOURCE_2,
        paths: ['src/b.rs'],
        shipping_commits: [MAIN],
      },
    ],
    ...extra,
  };
}

const options = {
  cli: 'hotsheet-cli',
  store: '/synthetic/store',
  project: '/synthetic/project',
  batch: 'batch-1',
  integratorId: 'integrator',
  integratorSession: 'session',
  attribution: '/synthetic/ci-failure-attribution.mjs',
};

/** A fake process runner: routes by program and subcommand and records every call. */
function fake({ ledger = { version: 1, batches: { 'batch-1': batch() } }, runs = [], green = [], shown = {}, attribution } = {}) {
  const calls = [];
  const reply = (stdout, status = 0) => ({ status, stdout: typeof stdout === 'string' ? stdout : JSON.stringify(stdout), stderr: '' });
  const run = (binary, args, extra = {}) => {
    calls.push({ binary, args, input: extra.input });
    if (binary === 'gh') return reply(args.includes('--status') ? green : runs);
    if (binary === process.execPath) {
      const manifest = JSON.parse(readFileSync(args[args.indexOf('--manifest') + 1], 'utf8'));
      calls.at(-1).manifest = manifest;
      return reply(attribution);
    }
    const sub = args[args.indexOf('--project') + 2] ?? args[2];
    if (args.includes('coordination')) {
      if (sub === 'batch-status') return reply(ledger);
      if (sub === 'status') return reply({ state: { project_id: 'hotsheet2-0123456789ab' } });
      if (sub === 'batch-result') {
        const conclusion = args[args.indexOf('--conclusion') + 1];
        const current = ledger.batches['batch-1'];
        current.state = conclusion === 'success' ? 'green' : 'red';
        current.run = args[args.indexOf('--run') + 1];
        return reply({ batch: current, breaker: { consecutive_red: current.state === 'red' ? 1 : 0 }, notify: null });
      }
      if (sub === 'batch-follow-ups') {
        const filed = JSON.parse(readFileSync(args[args.indexOf('--attribution-file') + 1], 'utf8')).filed;
        return reply({
          ...ledger.batches['batch-1'],
          attributed: true,
          failures: filed.filter((f) => f.kind !== 'flaky').map((f) => ({ key: f.key, follow_up: f.slug })),
        });
      }
      if (sub === 'batch-recover') return reply({ consecutive_red: 0 });
    }
    if (args[2] === 'show') return reply(shown[args[3]] ?? '---\nstatus: started\n---\n');
    if (args[2] === 'edit') return reply('Updated');
    throw new Error(`unexpected call ${binary} ${args.join(' ')}`);
  };
  return { run, calls };
}

function scratch(t) {
  const directory = mkdtempSync(join(tmpdir(), 'hs2-9g0m3v-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  return directory;
}

test('HS2-9G0M3V the manifest note carries the CI gate commit ci-gate reads and every batch fact', ROOT_TEST_OPTIONS, () => {
  const note = manifestNote(batch(), batch().tickets[0], 'hotsheet2-0123456789ab');
  assert.ok(note.startsWith('## Batch manifest\n'));
  assert.ok(note.endsWith(`${MARKER} batch-1`));
  const manifest = JSON.parse(/```json\n([\s\S]*?)\n```/.exec(note)[1]);
  assert.deepEqual(manifest, {
    batch_id: 'batch-1',
    ticket: '@hotsheet2-0123456789ab/git-local:native-1',
    slug: 'HS2-AAA111',
    operation: 'op-1',
    source_commits: [SOURCE_1],
    shipping_commits: [SHIP_1],
    main_commit: MAIN,
    members: ['HS2-AAA111', 'HS2-BBB222'],
    smoke_checks: ['cargo lint', 'npm run typecheck'],
  });
  const ticket = [
    '---',
    'status: started',
    'started_phase: final_testing',
    '---',
    '<!-- hotsheet:notes:begin -->',
    note,
    '<!-- hotsheet:notes:end -->',
  ].join('\n');
  assert.equal(waitingCommit(ticket), MAIN);
});

test('HS2-9G0M3V record writes one manifest note and integration record per ticket, idempotently', ROOT_TEST_OPTIONS, () => {
  const recorded = [];
  const { run, calls } = fake({ shown: { 'HS2-BBB222': `---\n---\n${MARKER} batch-1\n` } });
  const result = record(options, { run, recordIntegrationFn: (input) => recorded.push(input) });
  assert.deepEqual(
    result.tickets.map((ticket) => [ticket.slug, ticket.note]),
    [
      ['HS2-AAA111', 'added'],
      ['HS2-BBB222', 'existing'],
    ],
  );
  const edits = calls.filter((call) => call.args[2] === 'edit');
  assert.equal(edits.length, 1);
  assert.deepEqual(edits[0].args.slice(3), ['HS2-AAA111', '--note-file', '-', '--actor-role', 'ai', '--actor-id', 'integrator']);
  assert.ok(edits[0].input.includes(`CI gate commit: ${MAIN}`));
  assert.deepEqual(recorded, [
    {
      project: '/synthetic/project',
      ticket: '@hotsheet2-0123456789ab/git-local:native-1',
      operation: 'op-1',
      source: [SOURCE_1],
      shipping: [SHIP_1],
    },
    {
      project: '/synthetic/project',
      ticket: '@hotsheet2-0123456789ab/git-local:native-2',
      operation: 'op-2',
      source: [SOURCE_2],
      shipping: [MAIN],
    },
  ]);
  for (const state of ['integrating', 'aborted']) {
    const early = fake({ ledger: { version: 1, batches: { 'batch-1': batch(state) } } });
    assert.throws(() => record(options, { run: early.run, recordIntegrationFn: () => {} }), /after coordination batch-pushed/);
  }
});

test('HS2-9G0M3V ci records nothing while the batch run is missing, running or cancelled', ROOT_TEST_OPTIONS, () => {
  const completed = (conclusion) => ({
    databaseId: 9,
    status: 'completed',
    conclusion,
    headSha: MAIN,
    event: 'push',
    workflowName: 'CI',
    createdAt: '2026-11-05T00:00:00Z',
  });
  for (const [runs, status] of [
    [[], 'pending'],
    [[{ ...completed(null), status: 'in_progress' }], 'pending'],
    [[{ ...completed('success'), headSha: 'd'.repeat(40) }], 'pending'],
    [[completed('cancelled')], 'inconclusive'],
  ]) {
    const { run, calls } = fake({ runs });
    assert.equal(ci(options, { run }).status, status);
    assert.ok(!calls.some((call) => call.args.includes('batch-result')));
  }
});

test('HS2-9G0M3V a green batch run records success once and makes every ticket completable', ROOT_TEST_OPTIONS, () => {
  const { run, calls } = fake({
    runs: [
      { databaseId: 7, status: 'completed', conclusion: 'failure', headSha: MAIN, event: 'push', workflowName: 'CI', createdAt: '2026-11-05T00:00:00Z' },
      { databaseId: 8, status: 'completed', conclusion: 'success', headSha: MAIN, event: 'push', workflowName: 'CI', createdAt: '2026-11-05T01:00:00Z' },
    ],
  });
  const result = ci(options, { run });
  assert.equal(result.status, 'green');
  assert.equal(result.run, 8);
  assert.equal(result.completable, true);
  const recorded = calls.find((call) => call.args.includes('batch-result')).args;
  assert.deepEqual(recorded.slice(recorded.indexOf('batch-result')), [
    'batch-result',
    '--id',
    'integrator',
    '--session',
    'session',
    '--batch',
    'batch-1',
    '--run',
    '8',
    '--conclusion',
    'success',
  ]);
  // A concluded batch is reported without another gh or result call.
  const again = ci(options, { run });
  assert.equal(again.status, 'green');
});

test('HS2-9G0M3V a red batch run is attributed and its non-flaky follow-ups recorded', ROOT_TEST_OPTIONS, (t) => {
  const red = { databaseId: 11, status: 'completed', conclusion: 'failure', headSha: MAIN, event: 'push', workflowName: 'CI', createdAt: '2026-11-05T00:00:00Z' };
  const { run, calls } = fake({
    runs: [red],
    attribution: {
      filed: [
        { key: 'k1', kind: 'failure', slug: 'HS2-CCC333', links: ['HS2-AAA111'] },
        { key: 'k2', kind: 'flaky', slug: 'HS2-DDD444', links: [] },
      ],
    },
  });
  const result = ci(options, { run, scratch: scratch(t) });
  assert.equal(result.status, 'red');
  assert.equal(result.completable, true);
  assert.deepEqual(result.follow_ups, ['HS2-CCC333']);
  const attribution = calls.find((call) => call.binary === process.execPath);
  assert.equal(attribution.args[0], '/synthetic/ci-failure-attribution.mjs');
  assert.equal(attribution.args[attribution.args.indexOf('--run') + 1], '11');
  assert.equal(attribution.manifest.version, 1);
  assert.equal(attribution.manifest.shipping_sha, MAIN);
  assert.deepEqual(attribution.manifest.tickets[0].ticket, {
    project_id: 'hotsheet2-0123456789ab',
    connection_id: 'git-local',
    native_id: 'native-1',
  });
  // Section scopes are not files.
  assert.deepEqual(attribution.manifest.tickets[0].changed_files, ['src/a.rs']);
  assert.ok(calls.some((call) => call.args.includes('batch-follow-ups')));
});

test('HS2-9G0M3V a red run without filed failures stays blocked, and an attributed replay skips filing', ROOT_TEST_OPTIONS, (t) => {
  const red = { databaseId: 12, status: 'completed', conclusion: 'timed_out', headSha: MAIN, event: 'push', workflowName: 'CI', createdAt: '2026-11-05T00:00:00Z' };
  const empty = fake({ runs: [red], attribution: { filed: [{ key: 'k2', kind: 'flaky', slug: 'HS2-DDD444' }] } });
  const blocked = ci(options, { run: empty.run, scratch: scratch(t) });
  assert.equal(blocked.completable, false);
  assert.match(blocked.reason, /file one by hand/);
  assert.ok(!empty.calls.some((call) => call.args.includes('batch-follow-ups')));
  const attributed = fake({ runs: [red], ledger: { version: 1, batches: { 'batch-1': batch('red', { attributed: true }) } } });
  const replay = ci(options, { run: (binary, args, extra) => {
    const result = attributed.run(binary, args, extra);
    if (args.includes('batch-result')) {
      const parsed = JSON.parse(result.stdout);
      parsed.batch.attributed = true;
      result.stdout = JSON.stringify(parsed);
    }
    return result;
  } });
  assert.equal(replay.completable, true);
  assert.ok(!attributed.calls.some((call) => call.binary === process.execPath));
});

test('HS2-9G0M3V recover clears the breaker only from the newest green main push run', ROOT_TEST_OPTIONS, () => {
  const none = fake();
  assert.equal(recover(options, { run: none.run }).status, 'red');
  assert.ok(!none.calls.some((call) => call.args.includes('batch-recover')));
  const { run, calls } = fake({
    green: [
      { conclusion: 'success', status: 'completed', headBranch: 'main', event: 'push', workflowName: 'CI', headSha: MAIN, databaseId: 21, createdAt: '2026-11-05T02:00:00Z' },
    ],
  });
  assert.equal(recover(options, { run }).status, 'recovered');
  const args = calls.find((call) => call.args.includes('batch-recover')).args;
  assert.deepEqual(args.slice(args.indexOf('--run')), ['--run', '21', '--main-commit', MAIN]);
});

test('HS2-9G0M3V helpers pick the exact batch run and build the attribution manifest', ROOT_TEST_OPTIONS, () => {
  assert.equal(batchRun([{ headSha: MAIN, workflowName: 'Platforms', event: 'push', databaseId: 1 }], MAIN), null);
  // HS2-WKEN4X: a dispatched full CI run counts; a CI quick run never does.
  assert.equal(batchRun([{ headSha: MAIN, workflowName: 'CI', event: 'workflow_dispatch', databaseId: 2, createdAt: '2026-11-05T00:00:00Z' }], MAIN)?.databaseId, 2);
  assert.equal(batchRun([{ headSha: MAIN, workflowName: 'CI quick', event: 'push', databaseId: 3 }], MAIN), null);
  assert.throws(() => batchRun({}, MAIN), /non-array/);
  assert.equal(attributionManifest(batch(), 'p').tickets.length, 2);
  assert.throws(() => parseArgs(['ci', '--project', '.']), /--store/);
  assert.throws(() => parseArgs(['ci', '--project', '.', '--store', '.', '--integrator-id', 'i', '--integrator-session', 's']), /--batch/);
  assert.throws(() => parseArgs(['merge']), /Expected/);
  assert.throws(() => parseArgs(['ci', '--bogus', 'x']), /Unknown/);
  assert.equal(
    parseArgs(['recover', '--project', '.', '--store', '.', '--integrator-id', 'i', '--integrator-session', 's']).action,
    'recover',
  );
});

// End to end: the real hotsheet-cli process against an isolated home, a synthetic store, a synthetic
// checkout and a bare remote. Only `gh` and the attribution tool are faked.
const repoRoot = join(dirname(fileURLToPath(import.meta.url)), '..');
const cliBinary = process.env.HS2_HOTSHEET_CLI ?? join(repoRoot, 'target/debug/hotsheet-cli');
test(
  'HS2-9G0M3V end to end: open, push once, record, red CI follow-ups gate completion, breaker recovery',
  { ...ROOT_TEST_OPTIONS, skip: existsSync(cliBinary) ? false : `no hotsheet-cli at ${cliBinary}; build it or set HS2_HOTSHEET_CLI` },
  (t) => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'hs2-9g0m3v-e2e-')));
    t.after(() => rmSync(base, { recursive: true, force: true }));
    const home = join(base, 'home');
    const store = join(base, 'store');
    const project = join(base, 'project');
    const remote = join(base, 'remote.git');
    for (const dir of [home, store, project]) mkdirSync(dir, { recursive: true });
    // HS2-KKDZF4: an explicit environment, scrubbed of repository-locating git variables.
    const env = withoutGitRepositoryEnv({
      PATH: process.env.PATH,
      HOME: home,
      HOTSHEET_HOME: home,
      HOTSHEET_ACTOR_ROLE: 'system',
      GIT_AUTHOR_NAME: 'Hot Sheet Test',
      GIT_AUTHOR_EMAIL: 'test@invalid.example',
      GIT_COMMITTER_NAME: 'Hot Sheet Test',
      GIT_COMMITTER_EMAIL: 'test@invalid.example',
      GIT_CONFIG_GLOBAL: join(home, 'gitconfig'),
      GIT_CONFIG_NOSYSTEM: '1',
    });
    const run = (binary, args, cwd = base) =>
      execFileSync(binary, args, { cwd, env, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] }).trim();
    const gitIn = (cwd, ...args) => run('git', args, cwd);
    const hs = (...args) => run(cliBinary, ['-C', store, ...args]);
    const coord = (...args) => JSON.parse(hs('coordination', '--project', project, ...args));
    hs('init', '--prefix', 'TS');
    gitIn(project, 'init', '-q', '-b', 'main');
    writeFileSync(join(project, 'base.txt'), 'base\n');
    gitIn(project, 'add', 'base.txt');
    gitIn(project, 'commit', '-qm', 'base');
    gitIn(project, 'init', '-q', '--bare', remote);
    gitIn(project, 'remote', 'add', 'origin', remote);
    gitIn(project, 'push', '-q', '-u', 'origin', 'main');
    const connection = createHash('sha256').update(realpathSync(store)).digest('hex').slice(0, 16);
    coord('strategy-allow', '--strategy', 'batch', '--reason', 'synthetic throughput', '--max-red-batches', '1');
    const id = ['--id', 'integrator', '--session', 'session'];
    coord('register', '--role', 'integrator', ...id, '--strategy', 'batch', '--all-participants-upgraded', '--lease-seconds', '3600');
    const handoffs = ['one', 'two'].map((name) => {
      const slug = /Created (\S+)/.exec(hs('new', '--title', `Synthetic ${name}`, '--category', 'feature', '--up-next'))[1];
      const native = /^id: (\S+)$/m.exec(hs('show', slug))[1];
      const worktree = join(base, `worktree-${name}`);
      const baseSha = gitIn(project, 'rev-parse', 'main');
      gitIn(project, 'worktree', 'add', '-qb', `work-${name}`, worktree, baseSha);
      writeFileSync(join(worktree, `${name}.txt`), `${name}\n`);
      gitIn(worktree, 'add', `${name}.txt`);
      gitIn(worktree, 'commit', '-qm', `${slug} synthetic`);
      const commit = gitIn(worktree, 'rev-parse', 'HEAD');
      const worker = ['--id', `worker-${name}`, '--session', 'worker-session'];
      coord('register', '--role', 'worker', ...worker);
      coord('assign', ...id, '--worker', `worker-${name}`, '--worker-session', 'worker-session', '--operation', `op-${name}`,
        '--connection', connection, '--native-id', native, '--slug', slug, '--base', baseSha);
      hs('claim', slug, '--worker', `worker-${name}`, '--eta', '10m');
      coord('worker', ...worker, '--assignment', `op-${name}`, '--phase', 'accepted');
      hs('release', slug, '--worker', `worker-${name}`);
      hs('edit', slug, '--note', `## Integration handoff\nVerified synthetic commit ${commit}`);
      coord('worker', ...worker, '--assignment', `op-${name}`, '--phase', 'handoff', '--commit', commit);
      return { slug, commit, operation: `op-${name}` };
    });
    coord('batch-open', ...id, '--batch', 'batch-1', '--assignment', 'op-one', '--assignment', 'op-two');
    for (const handoff of handoffs) gitIn(project, 'cherry-pick', handoff.commit);
    const main = gitIn(project, 'rev-parse', 'HEAD');
    const first = gitIn(project, 'rev-parse', 'HEAD~1');
    gitIn(project, 'push', '-q', 'origin', 'main');
    coord('batch-pushed', ...id, '--batch', 'batch-1', '--main-commit', main, '--shipping', `op-one=${first}`,
      '--shipping', `op-two=${main}`, '--smoke-check', 'cargo lint');
    const options = {
      cli: cliBinary,
      store,
      project,
      batch: 'batch-1',
      integratorId: 'integrator',
      integratorSession: 'session',
      attribution: join(base, 'attribution.mjs'),
    };
    const real = (binary, args, extra = {}) =>
      spawnSync(binary, args, { cwd: base, env, encoding: 'utf8', input: extra.input });
    // The real integration recorder checks the bare remote; run it from this process's env.
    const recorded = record(options, {
      run: real,
      recordIntegrationFn: (input) => {
        const result = spawnSync(process.execPath, [
          join(repoRoot, 'scripts/integration-record.mjs'),
          '--project', input.project, '--ticket', input.ticket, '--operation', input.operation,
          ...input.source.flatMap((sha) => ['--source', sha]),
          ...input.shipping.flatMap((sha) => ['--shipping', sha]),
        ], { cwd: base, env, encoding: 'utf8' });
        assert.equal(result.status, 0, result.stderr);
      },
    });
    assert.deepEqual(recorded.tickets.map((ticket) => ticket.note), ['added', 'added']);
    // Replaying the record step adds nothing.
    assert.deepEqual(
      record(options, { run: real, recordIntegrationFn: () => {} }).tickets.map((ticket) => ticket.note),
      ['existing', 'existing'],
    );
    for (const handoff of handoffs) {
      const shown = hs('show', handoff.slug);
      assert.ok(shown.includes(`CI gate commit: ${main}`));
      assert.equal(shown.split(`${MARKER} batch-1`).length, 2);
    }
    const bug = /Created (\S+)/.exec(hs('new', '--title', 'Synthetic CI failure', '--category', 'bug'))[1];
    const faked = (binary, args, extra) => {
      if (binary === 'gh')
        return {
          status: 0,
          stderr: '',
          stdout: JSON.stringify(
            args.includes('--status')
              ? [{ conclusion: 'success', status: 'completed', headBranch: 'main', event: 'push', workflowName: 'CI', headSha: main, databaseId: 31, createdAt: '2026-11-05T01:00:00Z' }]
              : [{ databaseId: 30, status: 'completed', conclusion: 'failure', headSha: main, event: 'push', workflowName: 'CI', createdAt: '2026-11-05T00:00:00Z' }],
          ),
        };
      if (binary === process.execPath)
        return { status: 0, stderr: '', stdout: JSON.stringify({ filed: [{ key: 'synthetic-key', kind: 'failure', slug: bug, links: [handoffs[0].slug] }] }) };
      return real(binary, args, extra);
    };
    assert.throws(() => coord('mark', ...id, '--assignment', 'op-one', '--phase', 'done'));
    const red = ci(options, { run: faked, scratch: base });
    assert.equal(red.status, 'red');
    assert.match(red.notify, /fell back to serial/);
    assert.deepEqual(red.follow_ups, [bug]);
    for (const handoff of handoffs) coord('mark', ...id, '--assignment', handoff.operation, '--phase', 'done');
    assert.equal(coord('status').batches.effective_strategy, 'serial');
    assert.equal(recover(options, { run: faked }).status, 'recovered');
    assert.equal(coord('status').batches.effective_strategy, 'batch');
  },
);

// HS2-GT57BQ: ci-staged batches test the staged SHA on the integration branch and reach main
// only through an exact promotion.
const STAGED = 'e'.repeat(40);

function stagedBatch(state = 'ci', extra = {}) {
  const value = batch(state, extra);
  delete value.main_commit;
  value.staging = { branch: 'integration', base_commit: MAIN, staged_commit: STAGED, ...extra.staging };
  return value;
}

function stagedFake(initial = 'ci', { runs = [], attribution, pushFails = false, train } = {}) {
  const ledger = { version: 2, batches: { 'batch-1': stagedBatch(initial) } };
  const base = fake({ ledger, runs, attribution });
  const calls = base.calls;
  const run = (binary, args, extra = {}) => {
    if (binary === 'bash') {
      calls.push({ binary, args, cwd: extra.cwd });
      return pushFails
        ? { status: 1, stdout: '', stderr: 'Remote main moved and no longer fast-forwards' }
        : { status: 0, stdout: '', stderr: '' };
    }
    if (binary === 'git') {
      calls.push({ binary, args });
      return { status: 0, stdout: '', stderr: '' };
    }
    if (args.includes('batch-promote')) {
      calls.push({ binary, args });
      const current = ledger.batches['batch-1'];
      current.state = 'promoted';
      current.main_commit = args[args.indexOf('--main-commit') + 1];
      if (train) current.staging.train = train;
      return { status: 0, stdout: JSON.stringify(current), stderr: '' };
    }
    return base.run(binary, args, extra);
  };
  return { run, calls, ledger };
}

const stagedRun = (conclusion, databaseId = 21) => ({
  databaseId,
  status: 'completed',
  conclusion,
  headSha: STAGED,
  event: 'push',
  workflowName: 'CI',
  createdAt: '2026-11-05T00:00:00Z',
});

test('HS2-GT57BQ a staged manifest gates on the staged SHA and defers integration records until promotion', ROOT_TEST_OPTIONS, () => {
  const note = manifestNote(stagedBatch(), stagedBatch().tickets[0], 'hotsheet2-0123456789ab');
  const manifest = JSON.parse(/```json\n([\s\S]*?)\n```/.exec(note)[1]);
  assert.equal(manifest.staged_commit, STAGED);
  assert.equal(manifest.staging_branch, 'integration');
  assert.equal(manifest.main_commit, undefined);
  assert.ok(note.includes(`CI gate commit: ${STAGED}`));
  assert.equal(gateCommit(stagedBatch()), STAGED);
  assert.equal(gateCommit(batch()), MAIN);
  const recorded = [];
  const { run } = stagedFake();
  const result = record(options, { run, recordIntegrationFn: (input) => recorded.push(input) });
  assert.equal(result.gate_commit, STAGED);
  assert.deepEqual(
    result.tickets.map((ticket) => ticket.integration),
    ['after promotion', 'after promotion'],
  );
  assert.deepEqual(recorded, []);
});

test('HS2-GT57BQ ci reads the staging branch run once and a green batch waits for promotion', ROOT_TEST_OPTIONS, () => {
  const { run, calls } = stagedFake('ci', { runs: [stagedRun('success')] });
  const result = ci(options, { run });
  assert.deepEqual([result.status, result.completable, result.next], ['green', false, 'promote']);
  const listed = calls.find((call) => call.binary === 'gh').args;
  assert.equal(listed[listed.indexOf('--branch') + 1], 'integration');
  assert.equal(listed[listed.indexOf('--commit') + 1], STAGED);
  // Reported again without another gh call.
  const again = ci(options, { run });
  assert.deepEqual([again.status, again.next], ['green', 'promote']);
  assert.equal(calls.filter((call) => call.binary === 'gh').length, 1);
});

test('HS2-0BJ1A3 a CI outage reports a missed cadence risk without moving main', ROOT_TEST_OPTIONS, () => {
  const fixture = stagedFake('ci');
  const run = (binary, args, input) => binary === 'gh'
    ? { status: 1, stdout: '', stderr: 'synthetic CI outage' }
    : fixture.run(binary, args, input);
  const result = ci(options, { run });
  assert.equal(result.status, 'ci_unavailable');
  assert.equal(result.completable, false);
  assert.equal(fixture.ledger.batches['batch-1'].state, 'ci');
  assert.ok(!fixture.calls.some((call) => call.args?.includes('batch-promote')));
});

test('HS2-GT57BQ a red staged run is attributed against the staged SHA and points at re-staging', ROOT_TEST_OPTIONS, (t) => {
  const { run, calls } = stagedFake('ci', {
    runs: [stagedRun('failure')],
    attribution: { filed: [{ key: 'k1', kind: 'failure', slug: 'HS2-CCC333', links: ['HS2-AAA111'] }] },
  });
  const result = ci(options, { run, scratch: scratch(t) });
  assert.deepEqual([result.status, result.completable, result.next], ['red', false, 'restage']);
  assert.deepEqual(result.follow_ups, ['HS2-CCC333']);
  assert.equal(calls.find((call) => call.binary === process.execPath).manifest.shipping_sha, STAGED);
});

test('HS2-GT57BQ promote fast-forwards main through push.sh, records the promotion, then integrations', ROOT_TEST_OPTIONS, () => {
  const recorded = [];
  const { run, calls } = stagedFake('green');
  const result = promote(options, { run, recordIntegrationFn: (input) => recorded.push(input) });
  assert.deepEqual([result.status, result.main_commit, result.completable], ['promoted', STAGED, true]);
  const push = calls.find((call) => call.binary === 'bash');
  assert.deepEqual(push.args.slice(1, 3), ['--promote', STAGED]);
  assert.ok(push.args[0].endsWith('scripts/push.sh'));
  const order = calls.map((call) => call.binary === 'bash' ? 'push' : call.args.includes('batch-promote') ? 'promote' : null).filter(Boolean);
  assert.deepEqual(order, ['push', 'promote']);
  assert.deepEqual(
    recorded.map((input) => input.operation),
    ['op-1', 'op-2'],
  );
  // A replay after promotion pushes nothing and re-records idempotently.
  const before = calls.filter((call) => call.binary === 'bash').length;
  promote(options, { run, recordIntegrationFn: () => {} });
  assert.equal(calls.filter((call) => call.binary === 'bash').length, before);
});

test('HS2-RCKZSE a promotion on a release train reports the departure every ticket rode', ROOT_TEST_OPTIONS, () => {
  const { run } = stagedFake('green', { train: 'command-1800000080' });
  const result = promote(options, { run, recordIntegrationFn: () => {} });
  assert.equal(result.train, 'command-1800000080');
  const plain = promote(options, { run: stagedFake('green').run, recordIntegrationFn: () => {} });
  assert.equal(Object.hasOwn(plain, 'train'), false, 'ci-staged without a train reports no train');
});

test('HS2-GT57BQ promotion is refused for unpromotable batches and when main moved', ROOT_TEST_OPTIONS, () => {
  for (const state of ['ci', 'red', 'restaged']) {
    const { run } = stagedFake(state);
    assert.throws(() => promote(options, { run, recordIntegrationFn: () => {} }), /only a green staged batch/);
  }
  const unstaged = fake();
  assert.throws(() => promote(options, { run: unstaged.run, recordIntegrationFn: () => {} }), /not staged/);
  const moved = stagedFake('green', { pushFails: true });
  assert.throws(() => promote(options, { run: moved.run, recordIntegrationFn: () => {} }), /no longer fast-forwards/);
  assert.ok(!moved.calls.some((call) => call.args?.includes('batch-promote')));
  assert.equal(moved.ledger.batches['batch-1'].state, 'green');
  assert.equal(parseArgs(['promote', '--project', '/p', '--store', '/s', '--batch', 'b', '--integrator-id', 'i', '--integrator-session', 'g']).action, 'promote');
});

function publishedStagedTip(t) {
  const directory = scratch(t);
  const home = join(directory, 'home');
  const remote = join(directory, 'code.git');
  const publisher = join(directory, 'publisher');
  const recovery = join(directory, 'recovery');
  const github = 'https://github.com/synthetic/orchestration.git';
  mkdirSync(home);
  const env = withoutGitRepositoryEnv({
    PATH: process.env.PATH,
    HOME: home,
    GIT_AUTHOR_NAME: 'Hot Sheet Test',
    GIT_AUTHOR_EMAIL: 'test@invalid.example',
    GIT_COMMITTER_NAME: 'Hot Sheet Test',
    GIT_COMMITTER_EMAIL: 'test@invalid.example',
    GIT_CONFIG_GLOBAL: join(directory, 'empty.gitconfig'),
    GIT_CONFIG_NOSYSTEM: '1',
  });
  const git = (cwd, ...args) =>
    execFileSync('git', args, { cwd, env, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] }).trim();
  const commit = (subject) => {
    git(publisher, 'commit', '-qm', subject, '--allow-empty');
    return git(publisher, 'rev-parse', 'HEAD');
  };
  git(directory, 'init', '-q', '--bare', '-b', 'main', remote);
  git(directory, 'clone', '-q', remote, publisher);
  const base = commit('start');
  git(publisher, 'push', '-q', 'origin', 'main');
  const source = git(publisher, 'commit-tree', `${base}^{tree}`, '-p', base, '-m', 'original parent handoff');
  git(publisher, 'push', '-q', 'origin', `${source}:refs/heads/synthetic-handoff`);
  git(directory, 'clone', '-q', remote, recovery);
  git(recovery, 'remote', 'set-url', 'origin', github);
  git(recovery, 'config', `url.${pathToFileURL(remote).href}.insteadOf`, github);
  git(publisher, 'switch', '-qc', 'integration');
  const parent = commit('staged parent');
  const sha = commit('exact green tip');
  git(publisher, 'push', '-q', 'origin', 'integration', `${sha}:refs/heads/main`);
  const later = commit('subsequent staging work');
  git(publisher, 'push', '-q', 'origin', 'integration');
  const item = (id, staged, stageBase, member, source) => ({
    ...stagedBatch('green'),
    id,
    run: '21',
    staging: { branch: 'integration', base_commit: stageBase, staged_commit: staged },
    tickets: [{ ...batch().tickets[member], source_commit: source, shipping_commits: [staged] }],
  });
  const ledger = { batches: {
    'parent': item('parent', parent, base, 0, source),
    'batch-1': item('batch-1', sha, parent, 1, sha),
  } };
  ledger.batches.parent.staging.implied_by = 'batch-1';
  ledger.batches['batch-1'].staging.parent = 'parent';
  const calls = [];
  const evidence = { ...stagedRun('success'), headSha: sha, headBranch: 'integration' };
  const run = (binary, args, extra = {}) => {
    calls.push({ binary, args });
    const reply = (value) => ({ status: 0, stdout: JSON.stringify(value), stderr: '' });
    if (binary === 'git') {
      assert.equal(extra.cwd, recovery);
      return spawnSync(binary, args, { ...extra, env, encoding: 'utf8' });
    }
    if (binary === 'gh') {
      assert.equal(extra.cwd, recovery);
      assert.deepEqual(args.slice(0, 5), ['run', 'view', '21', '--repo', 'github.com/synthetic/orchestration']);
      return reply(evidence);
    }
    assert.equal(binary, options.cli);
    const sub = args[args.indexOf('--project') + 2];
    if (sub === 'batch-status') return reply(ledger);
    if (sub === 'status') return reply({ state: { project_id: 'hotsheet2-0123456789ab' } });
    assert.equal(sub, 'batch-promote');
    assert.deepEqual(args.slice(-8), [
      '--id', 'integrator', '--session', 'session', '--batch', 'batch-1', '--main-commit', sha,
    ]);
    assert.equal(git(recovery, 'rev-parse', 'refs/remotes/origin/main'), sha);
    for (const stage of Object.values(ledger.batches)) {
      stage.state = 'promoted';
      stage.main_commit = sha;
    }
    return reply(ledger.batches['batch-1']);
  };
  return {
    base, source, parent, sha, later, git, publisher, recovery, remote, evidence, calls, ledger, run,
    options: { ...options, project: recovery, mainCommit: sha },
  };
}

test('HS2-MYCHV4 two clones project an already-published exact tip after staging advanced', ROOT_TEST_OPTIONS, (t) => {
  const f = publishedStagedTip(t);
  assert.equal(f.git(f.recovery, 'rev-parse', 'refs/remotes/origin/main'), f.base);
  assert.equal(f.git(f.remote, 'rev-parse', 'refs/heads/integration'), f.later);
  const before = f.git(f.remote, 'show-ref');
  assert.throws(() => reconcilePromoted(f.options, {
    run: f.run,
    recordIntegrationFn: () => { throw new Error('interrupted local projection'); },
  }), /interrupted local projection/);
  const first = reconcilePromoted(f.options, { run: f.run });
  assert.deepEqual(first.tickets.map(({ batch }) => batch), ['parent', 'batch-1']);
  assert.equal(first.status, 'reconciled');
  const priorPath = integrationRecordPath(f.recovery, '@hotsheet2-0123456789ab/git-local:native-1', 'op-1');
  assert.throws(() => f.git(f.recovery, 'merge-base', '--is-ancestor', f.source, f.sha));
  assert.deepEqual(JSON.parse(readFileSync(priorPath, 'utf8')).source_commits, [f.source]);
  const path = integrationRecordPath(f.recovery, '@hotsheet2-0123456789ab/git-local:native-2', 'op-2');
  const recorded = readFileSync(path, 'utf8');
  assert.deepEqual(JSON.parse(recorded).shipping_commits, [f.sha]);
  assert.deepEqual(reconcilePromoted(f.options, { run: f.run }), first);
  assert.equal(readFileSync(path, 'utf8'), recorded);
  assert.equal(f.git(f.remote, 'show-ref'), before);
  assert.ok(!f.calls.some(({ binary, args }) => binary === 'bash' || (binary === 'git' && args[0] === 'push')));
});

test('HS2-MYCHV4 local Green cannot stand in for the recorded exact staging push result', ROOT_TEST_OPTIONS, (t) => {
  const f = publishedStagedTip(t);
  const changes = [
    { conclusion: 'failure' },
    { status: 'in_progress' },
    { headSha: f.later },
    { headBranch: 'main' },
    { event: 'pull_request' },
    { workflowName: 'Platforms' },
    { databaseId: 22 },
  ];
  const original = { ...f.evidence };
  for (const change of changes) {
    Object.assign(f.evidence, original, change);
    assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /recorded run does not verify/);
  }
  f.ledger.batches['batch-1'].staging.implied_by = 'elsewhere';
  assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /directly recorded CI run/);
  assert.ok(!f.calls.some(({ args }) => args.includes('batch-promote') || args[0] === 'fetch'));
});

test('HS2-MYCHV4 stale tracking, unavailable origin and mismatched mappings fail closed', ROOT_TEST_OPTIONS, (t) => {
  const f = publishedStagedTip(t);
  const member = f.ledger.batches['batch-1'].tickets[0];
  f.git(f.recovery, 'fetch', '-q', 'origin', 'integration');
  member.shipping_commits = [f.later];
  assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /git merge-base failed/);
  member.shipping_commits = [f.sha];
  f.git(f.publisher, 'push', '-q', 'origin', `${f.later}:refs/heads/main`);
  assert.equal(f.git(f.recovery, 'rev-parse', 'refs/remotes/origin/main'), f.sha);
  assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /Actual origin\/main does not equal/);
  f.git(f.recovery, 'config', '--unset-all', `url.${pathToFileURL(f.remote).href}.insteadOf`);
  f.git(f.recovery, 'config', `url.${pathToFileURL(join(dirname(f.remote), 'absent')).href}.insteadOf`, 'https://github.com/synthetic/orchestration.git');
  assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /git ls-remote failed/);
  assert.ok(!f.calls.some(({ args }) => args.includes('batch-promote')));
});

test('HS2-MYCHV4 recovery refuses to write a member mapping changed during projection', ROOT_TEST_OPTIONS, (t) => {
  const f = publishedStagedTip(t);
  const run = (binary, args, extra) => {
    const result = f.run(binary, args, extra);
    if (args.includes('batch-promote')) f.ledger.batches['batch-1'].tickets[0].assignment = 'different-operation';
    return result;
  };
  assert.throws(() => reconcilePromoted(f.options, {
    run,
    recordIntegrationFn: () => assert.fail('unexpected integration record'),
  }), /operations changed during recovery/);
});

test('HS2-706ETM refuses invalid members and shipping outside the owning stage', ROOT_TEST_OPTIONS, (t) => {
  const f = publishedStagedTip(t);
  const before = f.git(f.remote, 'show-ref');
  const parent = f.ledger.batches.parent.tickets[0];
  const child = f.ledger.batches['batch-1'];
  const reject = (reason) => assert.throws(() => reconcilePromoted(f.options, {
    run: f.run,
    recordIntegrationFn: () => assert.fail('unexpected integration record'),
  }), reason);

  parent.shipping_commits = [f.sha];
  reject(/git merge-base failed/);
  parent.shipping_commits = [f.base];
  reject(/must follow its own batch base/);
  parent.shipping_commits = [f.parent, f.parent.toUpperCase()];
  reject(/Shipping contains a duplicate SHA/);
  parent.shipping_commits = [f.parent];

  parent.source_commit = f.git(f.recovery, 'rev-parse', `${f.source}^{tree}`);
  reject(/requires exact Git commits/);
  parent.source_commit = '9'.repeat(40);
  reject(/git cat-file failed/);
  parent.source_commit = f.source;

  child.staging.base_commit = f.base;
  reject(/promotion stack is incomplete or inconsistent/);
  child.staging.base_commit = f.parent;
  child.tickets[0].ticket = parent.ticket;
  reject(/unique operations and qualified tickets/);

  assert.ok(!f.calls.some(({ binary, args }) =>
    args.includes('batch-promote') || binary === 'bash' || (binary === 'git' && args.includes('push')),
  ));
  assert.equal(f.git(f.remote, 'show-ref'), before);
});

test('HS2-706ETM refuses altered ancestry and rechecks the projected stage identity', ROOT_TEST_OPTIONS, (t) => {
  const f = publishedStagedTip(t);
  const member = f.ledger.batches.parent.tickets[0];
  f.git(f.recovery, 'fetch', '-q', 'origin', 'main');
  const replacement = f.git(f.recovery, 'commit-tree', `${f.source}^{tree}`, '-p', f.base, '-p', f.source,
    '-m', 'replacement introduces the wrong source as shipping');
  f.git(f.recovery, 'replace', f.parent, replacement);
  f.git(f.recovery, 'merge-base', '--is-ancestor', f.source, f.parent);
  member.shipping_commits = [f.source];
  assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /git merge-base failed/);
  const graftPath = f.git(f.recovery, 'rev-parse', '--path-format=absolute', '--git-path', 'info/grafts');
  writeFileSync(graftPath, `${f.parent} ${f.base} ${f.source}\n`);
  f.git(f.recovery, '--no-replace-objects', 'merge-base', '--is-ancestor', f.source, f.parent);
  assert.throws(() => reconcilePromoted(f.options, { run: f.run }), /local Git graft file/);
  rmSync(graftPath);
  assert.ok(!f.calls.some(({ args }) => args.includes('batch-promote')));

  member.shipping_commits = [f.parent];
  const run = (binary, args, extra) => {
    const result = f.run(binary, args, extra);
    if (args.includes('batch-promote')) f.ledger.batches['batch-1'].staging.base_commit = f.base;
    return result;
  };
  assert.throws(() => reconcilePromoted(f.options, {
    run,
    recordIntegrationFn: () => assert.fail('unexpected integration record'),
  }), /operations changed during recovery/);
});

function stagedObjectFixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'hs2-staged-anchor-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const remote = join(root, 'remote.git');
  const writer = join(root, 'writer');
  const reader = join(root, 'reader');
  const env = withoutGitRepositoryEnv({
    PATH: process.env.PATH,
    HOME: root,
    GIT_AUTHOR_NAME: 'Hot Sheet Test',
    GIT_AUTHOR_EMAIL: 'test@invalid.example',
    GIT_COMMITTER_NAME: 'Hot Sheet Test',
    GIT_COMMITTER_EMAIL: 'test@invalid.example',
    GIT_AUTHOR_DATE: '2026-01-02T03:04:05Z',
    GIT_COMMITTER_DATE: '2026-01-02T03:04:05Z',
    GIT_CONFIG_GLOBAL: join(root, 'gitconfig'),
    GIT_CONFIG_NOSYSTEM: '1',
  });
  const executeGit = (cwd, args, input) =>
    execFileSync('git', args, { cwd, env, input, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] }).trim();
  const git = (cwd, ...args) => executeGit(cwd, args);
  const commit = (subject) => {
    git(writer, 'commit', '-qm', subject, '--allow-empty');
    return git(writer, 'rev-parse', 'HEAD');
  };
  git(root, 'init', '-q', '--bare', '-b', 'main', remote);
  git(root, 'clone', '-q', '--no-local', remote, writer);
  const base = commit('synthetic base');
  const sourceOne = git(writer, 'commit-tree', `${base}^{tree}`, '-p', base, '-m', 'detached original one');
  const sourceTwo = git(writer, 'commit-tree', `${base}^{tree}`, '-p', base, '-m', 'detached original two');
  const stagedOne = commit('first staged shipping change');
  const promoted = commit('second staged shipping change');
  git(writer, 'push', '-q', 'origin', 'main');
  git(root, 'clone', '-q', '--no-local', remote, reader);
  return { root, remote, writer, reader, env, executeGit, git, base, sourceOne, sourceTwo, stagedOne, promoted };
}

test('HS2-91NE78 inspects detached staged sources retained only by an exact portable anchor', ROOT_TEST_OPTIONS, (t) => {
  const { root, remote, writer, reader, env, executeGit, git, base, sourceOne, sourceTwo, stagedOne, promoted } =
    stagedObjectFixture(t);
  for (const source of [sourceOne, sourceTwo])
    assert.throws(() => git(reader, 'cat-file', '-e', `${source}^{commit}`));

  const nativeId = '01M80000000000000000000000';
  const member = (storeInstance, source, shipping) => ({
    storeInstance, ticketBranch: 'refs/heads/main', nativeId, operation: 'op-one', source, shipping: [shipping],
  });
  const value = {
    version: 1,
    codeRepository: 'github.com:123',
    promoted,
    stages: [
      { id: 'one', parent: null, branch: 'integration', base, staged: stagedOne,
        members: [member('01M80000000000000000000001', sourceOne, stagedOne)] },
      { id: 'two', parent: 'one', branch: 'integration', base: stagedOne, staged: promoted,
        members: [
          member('01M80000000000000000000002', sourceTwo, promoted),
          member('01M80000000000000000000003', sourceOne, promoted),
        ] },
    ],
    reportedCi: { workflow: 'CI', branch: 'integration', head: promoted, runId: 21, attempt: 2 },
  };
  const parents = [promoted, sourceOne, sourceTwo];
  const anchorMessage = (message, retained = parents) => executeGit(writer, [
    'commit-tree', `${promoted}^{tree}`, ...retained.flatMap((id) => ['-p', id]), '-F', '-',
  ], message);
  const anchor = anchorMessage(JSON.stringify(value, null, 2));
  assert.throws(() => inspectStagedBatchAnchor(reader, anchor), /Git evidence unavailable: cat-file/);
  git(writer, 'push', '-q', 'origin', `${anchor}:refs/heads/synthetic-evidence`);
  const script = fileURLToPath(new URL('./staged-batch-anchor.mjs', import.meta.url));
  const trace = join(root, 'offline-git-trace.jsonl');
  git(reader, 'config', 'remote.origin.promisor', 'true');
  const offline = spawnSync(process.execPath, [script, anchor], {
    cwd: reader,
    env: { ...env, GIT_TRACE2_EVENT: trace, GIT_NO_LAZY_FETCH: '0', GIT_ALLOW_PROTOCOL: 'file' },
    encoding: 'utf8',
  });
  assert.equal(offline.status, 1, offline.stderr);
  assert.match(offline.stderr, /requires a full non-promisor Git repository/);
  const commands = readFileSync(trace, 'utf8').trim().split('\n').map((line) => JSON.parse(line).argv).filter(Boolean);
  assert.ok(commands.some((args) => args.includes('--get-regexp')));
  assert.equal(commands.some((args) => args.includes('cat-file') || args.includes('fetch')), false);
  git(reader, 'config', '--unset', 'remote.origin.promisor');
  assert.throws(() => git(reader, 'cat-file', '-e', `${anchor}^{commit}`));
  git(reader, 'fetch', '-q', '--no-tags', 'origin', 'refs/heads/synthetic-evidence');
  assert.equal(git(reader, 'rev-parse', 'FETCH_HEAD'), anchor);
  for (const source of [sourceOne, sourceTwo])
    assert.throws(() => git(reader, 'merge-base', '--is-ancestor', source, promoted));

  const refs = [writer, reader, remote].map((repo) => git(repo, 'show-ref'));
  const expected = { version: 1, anchor, codeRepository: value.codeRepository, promoted,
    stages: value.stages, reportedCi: value.reportedCi };
  assert.deepEqual(inspectStagedBatchAnchor(writer, anchor), expected);
  assert.deepEqual(inspectStagedBatchAnchor(reader, anchor), expected);
  const cli = spawnSync(process.execPath, [script, anchor], { cwd: reader, env, encoding: 'utf8' });
  assert.equal(cli.status, 0, cli.stderr);
  assert.deepEqual(JSON.parse(cli.stdout), expected);
  assert.throws(() => inspectStagedBatchAnchor(reader, git(reader, 'rev-parse', `${promoted}^{tree}`)), /original commit object/);
  assert.throws(() => inspectStagedBatchAnchor(reader, 'HEAD'), /full Git object IDs/);

  const reject = (change, error) => {
    const changed = structuredClone(value);
    change(changed);
    assert.throws(() => inspectStagedBatchAnchor(writer, anchorMessage(JSON.stringify(changed))), error);
  };
  for (const retained of [[promoted, sourceOne], [promoted, sourceTwo, sourceOne], [...parents, base]])
    assert.throws(() => inspectStagedBatchAnchor(writer, anchorMessage(JSON.stringify(value), retained)), /ordered original sources/);
  reject((data) => { data.stages[0].members[0].shipping = [promoted]; }, /Git evidence unavailable: merge-base/);
  reject((data) => { data.stages[1].base = base; }, /recorded predecessor/);
  reject((data) => { data.stages[1].members[0].storeInstance = value.stages[0].members[0].storeInstance; }, /repeats a qualified/);
  for (const changed of [{ branch: 'main' }, { head: stagedOne }, { attempt: 0 }, { workflow: 'Platforms' }])
    reject((data) => { Object.assign(data.reportedCi, changed); }, /reported exact tip CI/);
  reject((data) => { data.stages = Array(65).fill(data.stages[0]); }, /bounded nonempty stage sequence/);
  reject((data) => { data.stages[0].members = Array(257).fill(data.stages[0].members[0]); }, /bounded nonempty member sequence/);
  reject((data) => { data.stages[0].members[0].shipping = Array(1025).fill(stagedOne); }, /bounded nonempty shipping sequence/);
  const duplicateVersion = JSON.stringify(value).replace('{"version":1', '{"version":2,"version":1');
  assert.throws(() => inspectStagedBatchAnchor(writer, anchorMessage(duplicateVersion)), /unambiguous JSON/);
  const oversize = anchorMessage(JSON.stringify({ value: 'x'.repeat(256 * 1024) }));
  assert.throws(() => inspectStagedBatchAnchor(writer, oversize), /Git evidence size limit/);

  const common = git(reader, 'rev-parse', '--path-format=absolute', '--git-common-dir');
  mkdirSync(join(common, 'info'), { recursive: true });
  for (const name of ['info/grafts', 'shallow']) {
    const metadata = join(common, name);
    writeFileSync(metadata, '');
    assert.throws(() => inspectStagedBatchAnchor(reader, anchor), /accessible history without local grafts or shallow boundaries/);
    rmSync(metadata);
  }
  assert.deepEqual([writer, reader, remote].map((repo) => git(repo, 'show-ref')), refs);
  assert.equal(existsSync(join(common, 'hotsheet-integrations')), false);
});

function stagedAnchorReview(t) {
  const fixture = stagedObjectFixture(t);
  const { root, writer, env, git, base, sourceOne, sourceTwo, stagedOne, promoted } = fixture;
  git(writer, 'update-ref', 'refs/remotes/origin/integration', promoted);
  git(writer, 'remote', 'set-url', 'origin', 'git@github.com:synthetic/staged-evidence.git');
  const store = (connectionId, lastDigit, prefix) => {
    const repository = join(root, connectionId);
    git(root, 'init', '-q', '-b', 'tickets', repository);
    const locator = join(repository, prefix);
    const instanceId = '01M8000000000000000000000' + lastDigit;
    mkdirSync(locator, { recursive: true });
    writeFileSync(join(locator, 'hotsheet-store.json'), JSON.stringify({ instanceId }));
    writeFileSync(join(locator, 'synthetic-ticket.md'), 'Synthetic staged anchor ticket\n');
    git(repository, 'add', '--', '.');
    git(repository, 'commit', '-qm', 'initialize synthetic store');
    return { connection_id: connectionId, provider: 'git', locator, instanceId, repository };
  };
  const sources = [store('git-one', '1', ''), store('git-two', '2', 'designated-store')];
  const nativeId = '01M80000000000000000000000';
  const member = (source, id, operation, commit, shipping) => ({
    ticket: { connection_id: source.connection_id, native_id: id },
    assignment: operation,
    source_commit: commit,
    shipping_commits: [shipping],
  });
  const first = member(sources[0], nativeId, 'op-one', sourceOne, stagedOne);
  const second = member(sources[1], nativeId, 'op-two', sourceTwo, promoted);
  const third = member(sources[0], '01M80000000000000000000003', 'op-three', sourceOne, promoted);
  const ledger = {
    version: 2,
    batches: {
      first: {
        id: 'first', state: 'green', tickets: [first],
        staging: { branch: 'integration', base_commit: base, staged_commit: stagedOne, implied_by: 'tip' },
      },
      tip: {
        id: 'tip', state: 'green', run: '21', tickets: [second, third],
        staging: { branch: 'integration', base_commit: stagedOne, staged_commit: promoted, parent: 'first' },
      },
    },
  };
  const common = git(writer, 'rev-parse', '--path-format=absolute', '--git-common-dir');
  const coordination = join(common, 'hotsheet-coordination');
  const ledgerPath = join(coordination, 'batches.json');
  mkdirSync(coordination);
  writeFileSync(ledgerPath, JSON.stringify(ledger));
  const statePath = join(coordination, 'state.json');
  writeFileSync(statePath, JSON.stringify({ claims: ['synthetic'] }));
  const checkout = {
    id: 'reviewed-synthetic-checkout',
    root: writer,
    sources: sources.map(({ connection_id, provider, locator }) => ({ connection_id, provider, locator })),
    store_instance_ids: Object.fromEntries(sources.map(({ connection_id, instanceId }) => [connection_id, instanceId])),
  };
  const review = {
    batch: 'tip', branch: 'integration', staged: promoted,
    repository: { identity: 'github.com:123', slug: 'synthetic/staged-evidence' },
    runId: 21, attempt: 2, checkout,
    bindings: [third, first, second].map(({ ticket, assignment }) => ({
      connectionId: ticket.connection_id, nativeId: ticket.native_id, operation: assignment,
      storeInstance: checkout.store_instance_ids[ticket.connection_id], ticketBranch: 'refs/heads/tickets',
    })),
  };
  const seenRequests = [];
  const expectedRequest = [
    'api', '--method', 'GET', '--hostname', 'github.com', 'repos/synthetic/staged-evidence/actions/runs/21/attempts/2',
  ];
  const repository = { id: 123, full_name: 'synthetic/staged-evidence' };
  const githubRun = {
    repository, head_repository: repository, id: 21, run_attempt: 2,
    head_branch: 'integration', head_sha: promoted, name: 'CI', path: '.github/workflows/ci.yml',
    event: 'push', status: 'completed', conclusion: 'success',
  };
  const verifier = ({ response = {}, beforeReply } = {}) => (request) => verifyReviewedStagedAttempt({
    ...request,
    run: (program, args, options) => {
      if (program !== 'gh')
        return spawnSync(program, args, {
          ...options,
          env: withoutGitRepositoryEnv({ ...options.env, ...env }),
          encoding: 'utf8',
        });
      seenRequests.push(args);
      beforeReply?.();
      return { status: 0, stdout: JSON.stringify({ ...githubRun, ...response }) };
    },
  });
  return {
    ...fixture, sources, common, ledger, ledgerPath, statePath, review, verifier,
    seenRequests, expectedRequest, githubRun,
  };
}

test('HS2-MRBG0T produces the same portable detached anchor from the exact reviewed staged attempt', ROOT_TEST_OPTIONS, (t) => {
  const {
    root, writer, reader, remote, env, git, common, ledgerPath, statePath, review, verifier,
    seenRequests, expectedRequest, githubRun, sources, sourceOne, sourceTwo, stagedOne, promoted,
  } = stagedAnchorReview(t);
  const trackedState = () => ({
    refs: [writer, reader, remote, ...sources.map((source) => source.repository)].map((repo) => git(repo, 'show-ref')),
    ledger: readFileSync(ledgerPath, 'utf8'),
    claims: readFileSync(statePath, 'utf8'),
    tickets: sources.map(({ locator }) => readFileSync(join(locator, 'synthetic-ticket.md'), 'utf8')),
  });
  const before = trackedState();
  const produced = produceStagedBatchAnchor(writer, review, { verifyAttempt: verifier() });
  const retry = { ...review, bindings: [...review.bindings].reverse() };
  assert.deepEqual(produceStagedBatchAnchor(writer, retry, { verifyAttempt: verifier() }), produced);
  assert.deepEqual(inspectStagedBatchAnchor(writer, produced.anchor), produced);
  assert.equal(produced.promoted, promoted);
  assert.equal(produced.codeRepository, 'github.com:123');
  assert.deepEqual(produced.reportedCi, { workflow: 'CI', branch: 'integration', head: promoted, runId: 21, attempt: 2 });
  assert.deepEqual(produced.stages.map((stage) => [stage.id, stage.parent]), [['first', null], ['tip', 'first']]);
  const [first, second, third] = produced.stages.flatMap((stage) => stage.members);
  assert.equal(first.nativeId, second.nativeId);
  assert.notEqual(first.storeInstance, second.storeInstance);
  assert.deepEqual([first.source, second.source, third.source], [sourceOne, sourceTwo, sourceOne]);
  assert.deepEqual([first.shipping, second.shipping, third.shipping], [[stagedOne], [promoted], [promoted]]);
  assert.deepEqual(git(writer, 'rev-list', '--parents', '-1', produced.anchor).split(' '), [
    produced.anchor, promoted, sourceOne, sourceTwo,
  ]);
  assert.deepEqual(seenRequests, [expectedRequest, expectedRequest]);
  // The headless entry point uses a synthetic gh executable on Unix. The injected API
  // transport above covers the same provider request and real Git path on Windows.
  if (process.platform !== 'win32') {
    const bin = join(root, 'bin');
    const reviewPath = join(root, 'review.json');
    mkdirSync(bin);
    writeFileSync(reviewPath, JSON.stringify(review));
    writeFileSync(join(bin, 'gh'), [
      '#!/usr/bin/env node',
      'const expected = ' + JSON.stringify(expectedRequest) + ';',
      'if (process.env.GH_REPO || JSON.stringify(process.argv.slice(2)) !== JSON.stringify(expected)) process.exit(1);',
      'process.stdout.write(' + JSON.stringify(JSON.stringify(githubRun)) + ');',
      '',
    ].join('\n'), { mode: 0o700 });
    const script = fileURLToPath(new URL('./staged-batch-anchor.mjs', import.meta.url));
    const cli = spawnSync(process.execPath, [script, 'produce', reviewPath], {
      cwd: writer,
      env: { ...env, PATH: [bin, dirname(process.execPath), env.PATH].join(delimiter), GH_REPO: 'ignored/other' },
      encoding: 'utf8',
    });
    assert.equal(cli.status, 0, cli.stderr);
    assert.deepEqual(JSON.parse(cli.stdout), produced);
  }
  assert.deepEqual(trackedState(), before);
  assert.equal(existsSync(join(common, 'hotsheet-integrations')), false);
  assert.equal(existsSync(join(common, 'hotsheet-batch-journals')), false);
  assert.doesNotMatch(git(writer, 'cat-file', 'commit', produced.anchor), /git-one|git-two|designated-store/);

  for (const source of [sourceOne, sourceTwo])
    assert.throws(() => git(reader, 'cat-file', '-e', source));
  git(writer, 'push', '-q', remote, produced.anchor + ':refs/heads/synthetic-evidence');
  git(reader, 'fetch', '-q', '--no-tags', 'origin', 'refs/heads/synthetic-evidence');
  assert.deepEqual(inspectStagedBatchAnchor(reader, produced.anchor), produced);
});

test('HS2-MRBG0T refuses unreviewed sources, stale history and unsuitable CI before emitting an object', ROOT_TEST_OPTIONS, (t) => {
  const { writer, git, ledger, ledgerPath, review, verifier, seenRequests, sources, base } = stagedAnchorReview(t);
  const unchanged = () => ({
    objects: git(writer, 'count-objects', '-v'),
    refs: git(writer, 'show-ref'),
    ledger: readFileSync(ledgerPath, 'utf8'),
  });
  const refuse = (edit, error, verifyAttempt = verifier()) => {
    const before = unchanged();
    const changed = structuredClone(review);
    edit(changed);
    assert.throws(() => produceStagedBatchAnchor(writer, changed, { verifyAttempt }), error);
    assert.deepEqual(unchanged(), before);
  };
  refuse((input) => { input.staged = base; }, /observed canonical staging ref/);
  refuse((input) => { input.repository.slug = 'synthetic/other'; }, /reviewed code repository/);
  refuse((input) => { input.runId = 22; }, /directly recorded exact staged run/);
  refuse((input) => { input.bindings.pop(); }, /missing its exact reviewed binding/);
  refuse((input) => { input.bindings.push(input.bindings[0]); }, /include a duplicate/);
  refuse((input) => { input.bindings.push({ ...input.bindings[0], operation: 'extra' }); }, /outside the selected/);
  refuse((input) => { input.bindings[0].operation = 'changed'; }, /missing its exact reviewed binding/);
  refuse((input) => { input.checkout.sources[0].provider = 'github'; }, /not a verified linked Git store/);
  refuse((input) => { input.checkout.store_instance_ids['git-one'] = sources[1].instanceId; }, /not a verified linked Git store/);
  refuse((input) => {
    input.checkout.sources[0].locator = sources[1].locator;
  }, /no longer proves the durable store identity/);
  refuse((input) => { input.bindings[0].ticketBranch = 'main'; }, /durable store, branch and operation/);
  refuse((input) => { input.bindings[0].ticketBranch = 'refs/heads/conflict'; }, /conflicting canonical ticket branches/);

  const badLedger = (edit, error) => {
    const changed = structuredClone(ledger);
    edit(changed);
    writeFileSync(ledgerPath, JSON.stringify(changed));
    try { refuse(() => {}, error); }
    finally { writeFileSync(ledgerPath, JSON.stringify(ledger)); }
  };
  badLedger((value) => { value.batches.tip.staging.implied_by = 'changed'; }, /directly recorded exact staged run/);
  badLedger((value) => { value.batches.tip.staging.base_commit = base; }, /incomplete or inconsistent/);
  badLedger((value) => { value.batches.first.tickets[0].shipping_commits = [review.staged]; }, /merge-base/);
  badLedger((value) => { value.batches.first.tickets[0].source_commit = 'f'.repeat(40); }, /cat-file/);
  assert.equal(seenRequests.length, 0);

  for (const response of [
    { conclusion: 'failure' },
    { run_attempt: 1 },
    { id: 22 },
    { name: 'Platforms' },
    { head_sha: base },
    { head_branch: 'other' },
    { repository: { id: 124, full_name: 'synthetic/staged-evidence' } },
  ]) {
    refuse(() => {}, /does not prove a successful direct CI push/, verifier({ response }));
  }
  refuse(() => {}, /verification unavailable/, () => { throw new Error('verification unavailable'); });
  const before = unchanged();
  const changedLedger = structuredClone(ledger);
  changedLedger.batches.tip.tickets[0].source_commit = base;
  try {
    assert.throws(() => produceStagedBatchAnchor(writer, review, {
      verifyAttempt: verifier({ beforeReply: () => writeFileSync(ledgerPath, JSON.stringify(changedLedger)) }),
    }), /staged segment changed while verifying CI/);
    assert.equal(git(writer, 'count-objects', '-v'), before.objects);
  } finally {
    writeFileSync(ledgerPath, JSON.stringify(ledger));
  }
  assert.deepEqual(unchanged(), before);

  const store = sources[0].repository;
  const branch = 'refs/heads/tickets';
  const saved = git(store, 'rev-parse', branch);
  git(store, 'switch', '-qc', 'synthetic-rebound');
  writeFileSync(join(sources[0].locator, 'hotsheet-store.json'), JSON.stringify({ instanceId: sources[1].instanceId }));
  git(store, 'commit', '-qam', 'change synthetic store identity');
  const rebound = git(store, 'rev-parse', 'HEAD');
  git(store, 'switch', '-q', 'tickets');
  try {
    refuse(() => {}, /no longer proves the durable store identity/, verifier({
      beforeReply: () => git(store, 'update-ref', branch, rebound, saved),
    }));
  } finally {
    git(store, 'update-ref', branch, saved);
  }

  try {
    refuse(() => {}, /requires a full non-promisor Git repository/, verifier({
      beforeReply: () => git(writer, 'config', 'remote.origin.promisor', 'true'),
    }));
  } finally {
    git(writer, 'config', '--unset', 'remote.origin.promisor');
  }
});

test('HS2-GT57BQ CI runs on the default staging branch the strategy and push wrapper use', ROOT_TEST_OPTIONS, () => {
  const workflow = readFileSync(join(dirname(fileURLToPath(import.meta.url)), '../.github/workflows/ci.yml'), 'utf8');
  // HS2-WKEN4X: a main push starts `CI quick`; the full `CI` workflow still runs per staged push.
  assert.match(workflow, /^on:\n {2}push:\n {4}branches: \[integration\]\n/m);
  const strategy = readFileSync(
    join(dirname(fileURLToPath(import.meta.url)), '../crates/hotsheet-coordination/src/coordination/strategy.rs'),
    'utf8',
  );
  assert.match(strategy, /pub const DEFAULT_STAGING_BRANCH: &str = "integration";/);
});
