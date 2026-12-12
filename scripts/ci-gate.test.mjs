import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { devNull, tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import {
  ciReportArgs,
  command,
  gateStatus,
  isCovered,
  latestGreenRun,
  parseStatusArgs,
  reportLatestRun,
  startedSlugs,
  streamWaitingCommit,
  verifyReviewedStagedAttempt,
  waitingCommit,
} from './ci-gate.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const oldSha = 'a'.repeat(40);
const greenSha = 'b'.repeat(40);
const futureSha = 'c'.repeat(40);

function stagedAttemptFixture(t) {
  const checkout = mkdtempSync(join(tmpdir(), 'hs2-staged-attempt-'));
  t.after(() => rmSync(checkout, { recursive: true, force: true }));
  const env = {
    ...withoutGitRepositoryEnv(process.env),
    GIT_CONFIG_GLOBAL: devNull,
    GIT_CONFIG_NOSYSTEM: '1',
  };
  const git = (...args) => execFileSync('git', args, { cwd: checkout, env, encoding: 'utf8' }).trim();
  const commit = (subject) =>
    git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.test', 'commit', '-q', '--allow-empty', '-m', subject);
  git('init', '-q', '-b', 'main');
  commit('base');
  const branch = 'integration/reviewed';
  git('switch', '-qc', branch);
  commit('reviewed stage');
  const head = git('rev-parse', 'HEAD');
  commit('stage advanced');
  const laterHead = git('rev-parse', 'HEAD');
  const refs = git('for-each-ref', '--format=%(refname) %(objectname)');
  const repository = { identity: 'github.com:417', slug: 'example/repo', checkout };
  const selected = { repository, branch, head, runId: 912, attempt: 2 };
  const githubRepository = { id: 417, full_name: 'Example/Repo' };
  const candidate = {
    id: 912,
    run_attempt: 2,
    repository: githubRepository,
    head_repository: githubRepository,
    head_branch: branch,
    head_sha: head,
    name: 'CI',
    path: '.github/workflows/ci.yml',
    event: 'push',
    status: 'completed',
    conclusion: 'success',
  };
  let providerCalls = 0;
  const withResponse = (response) => (binary, args, options) => {
    if (binary === 'git') {
      assert.equal(args[0], '--no-replace-objects');
      assert.equal(options.env.GIT_NO_LAZY_FETCH, '1');
      assert.equal(options.env.GIT_ALLOW_PROTOCOL, '');
      return command(binary, args, {
        ...options,
        env: { ...options.env, GIT_CONFIG_GLOBAL: devNull, GIT_CONFIG_NOSYSTEM: '1' },
      });
    }
    providerCalls++;
    assert.equal(binary, 'gh');
    assert.deepEqual(args, [
      'api', '--method', 'GET', '--hostname', 'github.com',
      'repos/example/repo/actions/runs/912/attempts/2',
    ]);
    assert.equal(options.cwd, checkout);
    assert.equal(Object.hasOwn(options.env, 'GH_REPO'), false);
    assert.equal(options.timeout, 30_000);
    assert.equal(options.maxBuffer, 1024 * 1024);
    assert.equal(options.killSignal, 'SIGKILL');
    if (response instanceof Error) throw response;
    return response;
  };
  return {
    selected, candidate, laterHead, withResponse,
    assertProviderCalls: (count) => assert.equal(providerCalls, count),
    assertRefsIntact: () => assert.equal(git('for-each-ref', '--format=%(refname) %(objectname)'), refs),
  };
}

test('HS2-ZACTSP verifies the exact historical staged attempt after the branch advances', ROOT_TEST_OPTIONS, (t) => {
  const { selected, candidate, withResponse, assertRefsIntact, assertProviderCalls } = stagedAttemptFixture(t);
  for (const suffix of ['', `@${selected.branch}`, `@refs/heads/${selected.branch}`]) {
    const response = { ...candidate, path: candidate.path + suffix };
    const result = verifyReviewedStagedAttempt({
      ...selected,
      run: withResponse({ status: 0, stdout: JSON.stringify(response) }),
    });
    assert.deepEqual(result, {
      codeRepository: 'github.com:417', workflow: 'CI', branch: selected.branch,
      head: selected.head, runId: 912, attempt: 2,
    });
  }
  assertProviderCalls(3);
  assertRefsIntact();
});

test('HS2-ZACTSP rejects mismatched, indirect and unsuitable GitHub attempt evidence', ROOT_TEST_OPTIONS, (t) => {
  const { selected, candidate, laterHead, withResponse, assertProviderCalls, assertRefsIntact } = stagedAttemptFixture(t);
  const unsuitable = [
    { id: 913 },
    { run_attempt: 3 },
    { run_attempt: undefined },
    { repository: { ...candidate.repository, id: 418 } },
    { repository: { ...candidate.repository, full_name: 'elsewhere/repo' } },
    { head_repository: { ...candidate.head_repository, id: 418 } },
    { head_repository: undefined },
    { head_branch: 'main' },
    { head_sha: laterHead },
    { name: 'Platforms' },
    { path: '.github/workflows/platforms.yml' },
    { path: '.github/workflows/ci.yml@refs/heads/main' },
    { event: 'workflow_dispatch' },
    { event: 'pull_request' },
    { status: 'in_progress' },
    { conclusion: 'failure' },
  ];
  for (const mismatch of unsuitable) {
    const run = withResponse({ status: 0, stdout: JSON.stringify({ ...candidate, ...mismatch }) });
    assert.throws(() => verifyReviewedStagedAttempt({ ...selected, run }), /exact reviewed staged attempt/);
  }
  const unavailable = [
    { status: 1, stderr: 'synthetic transport detail' },
    { status: 0, stdout: '<synthetic malformed response>' },
    new Error('synthetic timeout or output-buffer detail'),
  ];
  for (const response of unavailable) {
    assert.throws(
      () => verifyReviewedStagedAttempt({ ...selected, run: withResponse(response) }),
      (error) => error.message === 'Could not read the exact reviewed staged CI attempt' && error.cause === undefined,
    );
  }
  assertProviderCalls(unsuitable.length + unavailable.length);
  assertRefsIntact();
});

test('HS2-ZACTSP rejects noncanonical selectors and absent Git evidence before reading the provider', ROOT_TEST_OPTIONS, (t) => {
  const { selected, withResponse, assertProviderCalls, assertRefsIntact } = stagedAttemptFixture(t);
  const run = withResponse({ status: 0, stdout: '{}' });
  const invalid = [
    { repository: { ...selected.repository, identity: 'git.example.test:417' } },
    { repository: { ...selected.repository, identity: 'github.com:9007199254740992' } },
    { repository: { ...selected.repository, slug: 'example/..' } },
    { branch: 'main' },
    { branch: 'HEAD' },
    { branch: 'refs/heads/integration/reviewed' },
    { branch: 'integration//reviewed' },
    { head: 'abcd' },
    { runId: 0 },
    { attempt: undefined },
    { attempt: 0 },
    { attempt: 0x100000000 },
  ];
  for (const selector of invalid)
    assert.throws(() => verifyReviewedStagedAttempt({ ...selected, ...selector, run }), /reviewed|canonical/);
  assert.throws(() => verifyReviewedStagedAttempt({ ...selected, head: oldSha, run }), /unavailable locally/);
  assertProviderCalls(0);
  assertRefsIntact();
});

const recordedRuns = [
  {
    conclusion: 'success',
    status: 'completed',
    headBranch: 'other',
    event: 'push',
    workflowName: 'CI',
    headSha: futureSha,
    databaseId: 3,
    createdAt: '2026-10-17T09:00:00Z',
    url: 'https://example.test/3',
  },
  {
    conclusion: 'success',
    status: 'completed',
    headBranch: 'main',
    event: 'push',
    workflowName: 'CI',
    headSha: greenSha,
    databaseId: 2,
    createdAt: '2026-10-17T08:00:00Z',
    url: 'https://example.test/2',
  },
  {
    conclusion: 'success',
    status: 'completed',
    headBranch: 'main',
    event: 'schedule',
    workflowName: 'CI',
    headSha: futureSha,
    databaseId: 4,
    createdAt: '2026-10-17T10:00:00Z',
    url: 'https://example.test/4',
  },
  {
    conclusion: 'success',
    status: 'completed',
    headBranch: 'main',
    event: 'push',
    workflowName: 'CI',
    headSha: oldSha,
    databaseId: 1,
    createdAt: '2026-10-17T07:00:00Z',
    url: 'https://example.test/1',
  },
];

test('selects the latest successful main push CI run, regardless of input order', ROOT_TEST_OPTIONS, () => {
  assert.equal(latestGreenRun(recordedRuns)?.headSha, greenSha);
  assert.equal(latestGreenRun([]), null);
  assert.throws(() => latestGreenRun({}), /non-array/);
});

test('HS2-WSE3FJ never counts a daily, manual or called platform run as a per-commit gate', ROOT_TEST_OPTIONS, () => {
  const platformRuns = ['schedule', 'workflow_dispatch', 'push'].map((event, index) => ({
    conclusion: 'success',
    status: 'completed',
    headBranch: 'main',
    event,
    workflowName: 'Platforms',
    headSha: futureSha,
    databaseId: 10 + index,
    createdAt: `2026-11-03T0${index}:00:00Z`,
    url: `https://example.test/${10 + index}`,
  }));
  assert.equal(latestGreenRun(platformRuns), null);
  assert.equal(latestGreenRun([...platformRuns, ...recordedRuns])?.headSha, greenSha);
  const scheduledCi = { ...recordedRuns[1], event: 'schedule', headSha: futureSha, createdAt: '2026-11-03T09:00:00Z' };
  assert.equal(latestGreenRun([scheduledCi, ...recordedRuns])?.headSha, greenSha);
});

test('HS2-WKEN4X counts a dispatched full CI run on main but never a CI quick or scheduled run', ROOT_TEST_OPTIONS, () => {
  const dispatched = { ...recordedRuns[1], event: 'workflow_dispatch', headSha: futureSha, databaseId: 30, createdAt: '2026-11-04T09:00:00Z' };
  assert.equal(latestGreenRun([dispatched, ...recordedRuns])?.databaseId, 30);
  const quick = { ...dispatched, workflowName: 'CI quick', event: 'push', databaseId: 31, createdAt: '2026-11-04T10:00:00Z' };
  const scheduled = { ...dispatched, event: 'schedule', databaseId: 32, createdAt: '2026-11-04T11:00:00Z' };
  assert.equal(latestGreenRun([quick, scheduled, ...recordedRuns])?.headSha, greenSha);
  assert.equal(latestGreenRun([quick, scheduled, dispatched])?.databaseId, 30);
});

test('reads only listed ticket slugs and final-testing note markers', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(startedSlugs('*● HS2-ABC started title mentions HS2-OTHER\n● HS2-DEF started title\n'), [
    'HS2-ABC',
    'HS2-DEF',
  ]);
  const ticket = (phase, markers) =>
    `status: started\nstarted_phase: ${phase}\n<!-- hotsheet:notes:begin -->\n${markers}\n`;
  assert.equal(
    waitingCommit(ticket('final_testing', `CI gate commit: ${oldSha}\nCI gate commit: ${greenSha}`)),
    greenSha,
  );
  assert.equal(waitingCommit(ticket('working', `CI gate commit: ${greenSha}`)), null);
  assert.equal(
    waitingCommit(
      `status: completed\nstarted_phase: final_testing\n<!-- hotsheet:notes:begin -->\nCI gate commit: ${greenSha}`,
    ),
    null,
  );
  assert.equal(waitingCommit(ticket('final_testing', 'No marker')), null);
  assert.equal(
    waitingCommit(
      `---\nstatus: started\nstarted_phase: working\n---\n<!-- hotsheet:body:begin -->\nstarted_phase: final_testing\n<!-- hotsheet:notes:begin -->\nCI gate commit: ${greenSha}\n`,
    ),
    null,
  );
});

test('coverage distinguishes ancestor, non-ancestor, and missing local objects', ROOT_TEST_OPTIONS, () => {
  const run = (_binary, args) => ({ status: args[0] === 'merge-base' ? 0 : 0 });
  assert.equal(isCovered(oldSha, greenSha, run), 'covered');
  assert.equal(
    isCovered(oldSha, greenSha, (_binary, args) => ({ status: args[0] === 'merge-base' ? 1 : 0 })),
    'uncovered',
  );
  assert.equal(
    isCovered(oldSha, greenSha, (_binary, args) => ({
      status: args[0] === 'cat-file' && args[2].startsWith(greenSha) ? 1 : 0,
    })),
    'unknown',
  );
  assert.throws(() => isCovered('short', greenSha, run), /full commit SHAs/);
});

test('HS2-HBGGRQ streams a large ticket without losing its final CI marker', ROOT_TEST_OPTIONS, async () => {
  const script = `
    process.stdout.write('status: started\\nstarted_phase: final_testing\\n');
    process.stdout.write('<!-- hotsheet:notes:begin -->\\n');
    process.stdout.write('x'.repeat(2 * 1024 * 1024) + '\\n');
    process.stdout.write('CI gate commit: ${greenSha}\\n');
  `;
  assert.equal(await streamWaitingCommit(process.execPath, ['-e', script]), greenSha);
  await assert.rejects(
    streamWaitingCommit(process.execPath, ['-e', "process.stderr.write('synthetic failure'); process.exit(2)"]),
    /synthetic failure/,
  );
});

test('reports only explicit final-testing tickets covered by the green run', ROOT_TEST_OPTIONS, async () => {
  const calls = [];
  const run = (binary, args) => {
    calls.push([binary, ...args]);
    if (binary === 'gh') return { status: 0, stdout: JSON.stringify(recordedRuns) };
    if (binary === 'hotsheet-cli' && args[0] === 'ls') {
      return { status: 0, stdout: '*● HS2-ONE started first\n● HS2-TWO started second\n' };
    }
    if (args[0] === 'cat-file') return { status: 0 };
    if (args[0] === 'merge-base') return { status: args[2] === futureSha ? 1 : 0 };
    throw new Error(`unexpected command: ${binary} ${args.join(' ')}`);
  };
  const readTicket = async (slug) => {
    const marker = slug === 'HS2-ONE' ? oldSha : futureSha;
    return waitingCommit(
      `status: started\nstarted_phase: final_testing\n<!-- hotsheet:notes:begin -->\nCI gate commit: ${marker}\n`,
    );
  };
  const result = await gateStatus({ covers: oldSha, run, readTicket });
  assert.equal(result.green.headSha, greenSha);
  assert.equal(result.covers, 'covered');
  assert.deepEqual(result.waiting, [
    { slug: 'HS2-ONE', commit: oldSha, coverage: 'covered' },
    { slug: 'HS2-TWO', commit: futureSha, coverage: 'uncovered' },
  ]);
  assert.ok(calls.some((call) => call[0] === 'gh' && call.includes('--branch') && call.includes('main')));
});

test('HS2-C7WNH7 reads a recent completed success omitted by the success-filtered listing', ROOT_TEST_OPTIONS, async () => {
  const recent = recordedRuns[1];
  const older = recordedRuns[3];
  const calls = [];
  const run = (binary, args) => {
    calls.push([binary, ...args]);
    if (binary === 'gh') {
      return {
        status: 0,
        stdout: JSON.stringify(args.includes('--status') ? [older] : [older, recent]),
      };
    }
    if (binary === 'hotsheet-cli') return { status: 0, stdout: '' };
    if (args[0] === 'cat-file') return { status: 0 };
    if (args[0] === 'merge-base') return { status: args[3] === greenSha ? 0 : 1 };
    throw new Error(`unexpected command: ${binary} ${args.join(' ')}`);
  };
  const result = await gateStatus({ covers: greenSha, run });
  assert.deepEqual(result.green, recent);
  assert.equal(result.covers, 'covered');
  const listings = calls.filter(([binary]) => binary === 'gh');
  assert.equal(listings.length, 1);
  assert.ok(!listings[0].includes('--status'));
});

test('HS2-C7WNH7 retains older eligible successes when recent results cannot authorize completion', ROOT_TEST_OPTIONS, async () => {
  const recent = recordedRuns[1];
  const invalid = [
    { status: 'queued' },
    { status: 'in_progress' },
    { conclusion: 'failure' },
    { headBranch: 'other' },
    { event: 'schedule' },
    { workflowName: 'CI quick' },
    { workflowName: 'Platforms' },
    { headSha: 'short' },
    { headSha: [greenSha] },
    { databaseId: '2' },
    { createdAt: 0 },
    { createdAt: 'invalid' },
  ].map((fields) => ({ ...recent, ...fields }));
  const older = recordedRuns[3];
  const calls = [];
  const run = (binary, args) => {
    calls.push([binary, ...args]);
    if (binary === 'gh') {
      const rows = args.includes('--status') ? [...invalid, older] : invalid;
      return { status: 0, stdout: JSON.stringify(rows) };
    }
    if (binary === 'hotsheet-cli') return { status: 0, stdout: '' };
    throw new Error(`unexpected command: ${binary} ${args.join(' ')}`);
  };
  assert.equal(latestGreenRun([null, ...invalid]), null);
  assert.deepEqual((await gateStatus({ run })).green, older);
  const listings = calls.filter(([binary]) => binary === 'gh');
  assert.equal(listings.length, 2);
  assert.ok(!listings[0].includes('--status'));
  assert.deepEqual(listings[1].slice(listings[1].indexOf('--status'), listings[1].indexOf('--status') + 2), [
    '--status',
    'success',
  ]);
});

test('HS2-C7WNH7 preserves an empty gate and surfaces listing errors', ROOT_TEST_OPTIONS, async () => {
  const empty = (binary) => {
    assert.equal(binary, 'gh');
    return { status: 0, stdout: '[]' };
  };
  assert.deepEqual(await gateStatus({ covers: greenSha, run: empty }), {
    green: null,
    covers: null,
    waiting: [],
  });
  const offline = (binary, args) =>
    args.includes('--status') ? { status: 1, stderr: 'synthetic listing failure' } : empty(binary);
  await assert.rejects(gateStatus({ run: offline }), /synthetic listing failure/);
});

test('HS2-GX570J verifies an exact successful push CI run omitted by the listings', ROOT_TEST_OPTIONS, async () => {
  const recent = recordedRuns[1];
  const older = recordedRuns[3];
  const calls = [];
  const run = (binary, args) => {
    calls.push([binary, ...args]);
    if (binary === 'gh') {
      return { status: 0, stdout: JSON.stringify(args[1] === 'view' ? recent : [older]) };
    }
    if (binary === 'hotsheet-cli') return { status: 0, stdout: '' };
    if (args[0] === 'cat-file') return { status: 0 };
    if (args[0] === 'merge-base') return { status: args[2] === greenSha && args[3] === greenSha ? 0 : 1 };
    throw new Error(`unexpected command: ${binary} ${args.join(' ')}`);
  };
  const listed = await gateStatus({ covers: greenSha, run });
  assert.deepEqual(listed.green, older);
  assert.equal(listed.covers, 'uncovered');

  calls.length = 0;
  const exact = await gateStatus({ covers: greenSha, runId: recent.databaseId, run });
  assert.deepEqual(exact.green, recent);
  assert.equal(exact.covers, 'covered');
  const queries = calls.filter(([binary]) => binary === 'gh');
  assert.equal(queries.length, 1);
  assert.deepEqual(queries[0].slice(0, 5), ['gh', 'run', 'view', String(recent.databaseId), '--json']);
  assert.equal((await gateStatus({ covers: futureSha, runId: recent.databaseId, run })).covers, 'uncovered');
});

test('HS2-GX570J exact lookup ignores inherited repository overrides', ROOT_TEST_OPTIONS, () => {
  const source = `
    import assert from 'node:assert/strict';
    import { gateStatus } from ${JSON.stringify(new URL('./ci-gate.mjs', import.meta.url).href)};

    const calls = [];
    const run = (binary, args, options) => {
      assert.equal(binary, 'gh');
      calls.push(args[1]);
      if (args[1] === 'view') {
        assert.equal(options.env.GH_REPO, undefined);
        assert.equal(options.env.GIT_DIR, undefined);
        assert.equal(options.env.HS2_TEST_SENTINEL, 'retained');
        return { status: 0, stdout: '{}' };
      }
      assert.equal(options, undefined);
      assert.equal(process.env.GH_REPO, 'synthetic/other');
      return { status: 0, stdout: '[]' };
    };

    await gateStatus({ covers: 'a'.repeat(40), runId: 2, run });
    await gateStatus({ run });
    assert.deepEqual(calls, ['view', 'list', 'list']);
  `;
  execFileSync(process.execPath, ['--input-type=module', '-e', source], {
    env: {
      ...withoutGitRepositoryEnv(process.env),
      GH_REPO: 'synthetic/other',
      GIT_DIR: 'synthetic-git-dir',
      HS2_TEST_SENTINEL: 'retained',
    },
  });
});

test('HS2-GX570J rejects exact run evidence outside the selected push gate', ROOT_TEST_OPTIONS, async () => {
  const recent = recordedRuns[1];
  const runId = recent.databaseId;
  for (const change of [
    { databaseId: runId + 1 },
    { databaseId: String(runId) },
    { headBranch: 'integration' },
    { event: 'schedule' },
    { workflowName: 'CI quick' },
    { workflowName: 'Platforms' },
    { status: 'in_progress' },
    { conclusion: 'failure' },
    { headSha: [greenSha] },
    { createdAt: 'invalid' },
  ]) {
    const run = (binary, args) => {
      assert.equal(binary, 'gh');
      assert.equal(args[1], 'view');
      return { status: 0, stdout: JSON.stringify({ ...recent, ...change }) };
    };
    assert.deepEqual(await gateStatus({ covers: greenSha, runId, run }), {
      green: null,
      covers: null,
      waiting: [],
    });
  }
  const cannotRead = () => ({ status: 1, stderr: 'synthetic exact run lookup failure' });
  await assert.rejects(gateStatus({ covers: greenSha, runId, run: cannotRead }), /exact run lookup failure/);
  await assert.rejects(gateStatus({ covers: [greenSha], runId, run: cannotRead }), /full commit SHA/);
  await assert.rejects(gateStatus({ covers: greenSha, runId: '2', run: cannotRead }), /positive run id/);
});

test('HS2-GX570J status requires a positive safe decimal run id with a full covered SHA', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseStatusArgs(['status', '--run', '46931184865', '--covers', greenSha]), {
    branch: 'main',
    covers: greenSha,
    runId: 46931184865,
  });
  for (const id of ['0', '-1', '+1', '1e3', '2.5', '0002', ' 2', '2\n', '9007199254740992']) {
    assert.throws(() => parseStatusArgs(['status', '--run', id, '--covers', greenSha]), /usage/);
  }
  assert.throws(() => parseStatusArgs(['status', '--run', '2']), /usage/);
  assert.throws(() => parseStatusArgs(['status', '--run', '2', '--run', '3', '--covers', greenSha]), /usage/);
});

test('HS2-GT57BQ status reads the covering run on a ci-staged integration branch', ROOT_TEST_OPTIONS, async () => {
  const staged = recordedRuns.map((run) => (run.headBranch === 'other' ? { ...run, headBranch: 'integration' } : run));
  assert.equal(latestGreenRun(staged, 'integration')?.headSha, futureSha);
  assert.equal(latestGreenRun(staged)?.headSha, greenSha);
  const calls = [];
  const run = (binary, args) => {
    calls.push([binary, ...args]);
    if (binary === 'gh') return { status: 0, stdout: JSON.stringify(staged) };
    if (binary === 'hotsheet-cli') return { status: 0, stdout: '' };
    if (args[0] === 'cat-file' || args[0] === 'merge-base') return { status: 0 };
    throw new Error(`unexpected command: ${binary} ${args.join(' ')}`);
  };
  const result = await gateStatus({ covers: futureSha, branch: 'integration', run, readTicket: async () => null });
  assert.equal(result.green.headSha, futureSha);
  assert.equal(result.covers, 'covered');
  const listed = calls.find((call) => call[0] === 'gh');
  assert.equal(listed[listed.indexOf('--branch') + 1], 'integration');
  await assert.rejects(gateStatus({ branch: 'a..b', run }), /plain branch/);
  assert.deepEqual(parseStatusArgs(['status']), { branch: 'main', covers: undefined });
  assert.deepEqual(parseStatusArgs(['status', '--branch', 'integration', '--covers', futureSha]), {
    branch: 'integration',
    covers: futureSha,
  });
  for (const args of [
    ['status', '--covers', 'abc'],
    ['status', '--branch'],
    ['status', '--branch', 'x', '--branch', 'y'],
    ['status', '--other', 'x'],
    ['list'],
  ])
    assert.throws(() => parseStatusArgs(args), /usage/);
});

test('HS2-W4BC5Q translates the newest CI run into a hotsheet-cli ci report', ROOT_TEST_OPTIONS, () => {
  const run = {
    status: 'completed',
    conclusion: 'failure',
    headBranch: 'main',
    workflowName: 'CI',
    headSha: greenSha,
    createdAt: '2026-11-17T10:00:00Z',
    updatedAt: '2026-11-17T10:12:00Z',
    url: 'https://github.com/example/repo/actions/runs/7',
  };
  assert.deepEqual(ciReportArgs(run), [
    'ci',
    'report',
    '--status',
    'failure',
    '--sha',
    greenSha,
    '--started-at-ms',
    String(Date.parse('2026-11-17T10:00:00Z')),
    '--branch',
    'main',
    '--workflow',
    'CI',
    '--run-url',
    'https://github.com/example/repo/actions/runs/7',
    '--finished-at-ms',
    String(Date.parse('2026-11-17T10:12:00Z')),
  ]);
  const status = (fields) => ciReportArgs({ ...run, ...fields })?.[3];
  assert.equal(status({ conclusion: 'success' }), 'success');
  assert.equal(status({ conclusion: 'timed_out' }), 'failure');
  assert.equal(status({ conclusion: 'cancelled' }), 'cancelled');
  assert.equal(status({ status: 'in_progress', conclusion: '' }), 'in_progress');
  assert.equal(status({ status: 'queued', conclusion: '' }), 'queued');
  // A running run carries no finish time.
  assert.ok(!ciReportArgs({ ...run, status: 'in_progress', conclusion: '' }).includes('--finished-at-ms'));
  // Unusable entries report nothing.
  assert.equal(ciReportArgs(undefined), null);
  assert.equal(ciReportArgs({ ...run, headSha: 'nope' }), null);
  assert.equal(ciReportArgs({ ...run, createdAt: 'never' }), null);
  assert.equal(ciReportArgs({ ...run, status: 'completed', conclusion: 'mystery' }), null);
  // A non-http URL and an unsafe branch are left out rather than reported.
  const odd = ciReportArgs({ ...run, url: 'file:///x', headBranch: '../x' });
  assert.ok(!odd.includes('--run-url') && !odd.includes('--branch'));
});

test('HS2-W4BC5Q reports best effort and never throws', ROOT_TEST_OPTIONS, () => {
  const calls = [];
  const fake = (results) => (binary, args) => {
    calls.push([binary, ...args]);
    return results[binary];
  };
  const listed = {
    status: 0,
    stdout: JSON.stringify([
      {
        status: 'in_progress',
        conclusion: '',
        headBranch: 'main',
        workflowName: 'CI',
        headSha: greenSha,
        createdAt: '2026-11-17T10:00:00Z',
        updatedAt: '2026-11-17T10:01:00Z',
        url: 'https://github.com/example/repo/actions/runs/8',
      },
    ]),
  };
  assert.equal(reportLatestRun({ run: fake({ gh: listed, 'hotsheet-cli': { status: 0 } }) }), true);
  assert.deepEqual(calls[0].slice(0, 7), [
    'gh',
    'run',
    'list',
    '--branch',
    'main',
    '--workflow',
    'CI',
  ]);
  assert.deepEqual(calls[1].slice(0, 5), ['hotsheet-cli', 'ci', 'report', '--status', 'in_progress']);
  // No server (the CLI fails), a gh failure, garbage output, or a throwing runner: false, no throw.
  assert.equal(reportLatestRun({ run: fake({ gh: listed, 'hotsheet-cli': { status: 1 } }) }), false);
  assert.equal(reportLatestRun({ run: fake({ gh: { status: 1, stdout: '' } }) }), false);
  assert.equal(reportLatestRun({ run: fake({ gh: { status: 0, stdout: 'not json' } }) }), false);
  assert.equal(reportLatestRun({ run: fake({ gh: { status: 0, stdout: '[]' } }) }), false);
  assert.equal(
    reportLatestRun({
      run: () => {
        throw new Error('spawn gh ENOENT');
      },
    }),
    false,
  );
});
