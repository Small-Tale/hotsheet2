import assert from 'node:assert/strict';
import test from 'node:test';
import { platformAdmission, checkReleasePlatforms, releasePlatformMain, RELEASE_PLATFORM_JOBS, RELEASE_REPOSITORY } from './release-platform-gate.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const sha = 'a'.repeat(40);
const run = () => ({ id: 42, run_attempt: 2, run_number: 10, repository: { full_name: RELEASE_REPOSITORY }, path: '.github/workflows/platforms.yml', name: 'Platforms', event: 'workflow_dispatch', head_sha: sha, status: 'completed', conclusion: 'success' });
const jobs = () => RELEASE_PLATFORM_JOBS.map((name, index) => ({ id: index + 1, name, run_id: 42, run_attempt: 2, head_sha: sha, status: 'completed', conclusion: 'success' }));

test('HS2-5PEWKJ exact five-target core, desktop and browser proof admits a candidate', ROOT_TEST_OPTIONS, () => {
  assert.equal(RELEASE_PLATFORM_JOBS.length, 36);
  assert.equal(platformAdmission(run(), jobs(), sha).allowed, true);
  assert.equal(platformAdmission({ ...run(), event: 'schedule' }, jobs(), sha).allowed, true);
});

test('HS2-5PEWKJ green subsets, missing, duplicate and non-success jobs cannot authorize a tag', ROOT_TEST_OPTIONS, () => {
  for (const name of RELEASE_PLATFORM_JOBS) {
    assert.equal(platformAdmission(run(), jobs().filter((job) => job.name !== name), sha).allowed, false, name);
    for (const conclusion of ['failure', 'skipped', 'cancelled', 'neutral', null]) {
      const evidence = jobs();
      evidence.find((job) => job.name === name).conclusion = conclusion;
      assert.equal(platformAdmission(run(), evidence, sha).allowed, false, `${name}: ${conclusion}`);
    }
  }
  const evidence = jobs();
  assert.equal(platformAdmission(run(), [...evidence, evidence[0]], sha).allowed, false);
});

test('HS2-5PEWKJ wrong identity, ordinary CI, stale attempts and pending reruns refuse', ROOT_TEST_OPTIONS, () => {
  for (const patch of [
    { repository: { full_name: 'synthetic/fork' } }, { path: '.github/workflows/ci.yml' }, { name: 'CI' },
    { event: 'pull_request' }, { head_sha: 'b'.repeat(40) }, { status: 'in_progress' }, { conclusion: 'failure' },
    { run_attempt: 3 }, { id: 43 }, { run_attempt: null },
  ]) assert.equal(platformAdmission({ ...run(), ...patch }, jobs(), sha).allowed, false, JSON.stringify(patch));
  for (const patch of [{ run_id: 1 }, { run_attempt: 1 }, { head_sha: 'b'.repeat(40) }, { status: 'queued' }]) {
    const evidence = jobs();
    Object.assign(evidence[0], patch);
    assert.equal(platformAdmission(run(), evidence, sha).allowed, false);
  }
  assert.equal(platformAdmission(run(), null, sha).allowed, false);
  assert.equal(platformAdmission(run(), jobs(), 'HEAD').allowed, false);
});

test('HS2-5PEWKJ API reads every job page and revalidates the latest attempt', ROOT_TEST_OPTIONS, () => {
  const calls = [];
  const command = (program, args) => {
    assert.equal(program, 'gh');
    calls.push(args);
    if (args[1].includes('/workflows/')) return JSON.stringify([{ workflow_runs: [run()] }]);
    if (args[1].includes('/jobs?')) return JSON.stringify([{ jobs: jobs().slice(0, 20) }, { jobs: jobs().slice(20) }]);
    return JSON.stringify(run());
  };
  assert.equal(checkReleasePlatforms(sha, { command }).allowed, true);
  assert.equal(calls.length, 4);
  assert.deepEqual(calls[2].slice(-2), ['--paginate', '--slurp']);
  assert.match(calls[2][1], /attempts\/2\/jobs/);
  let reads = 0;
  const racing = (program, args) => args[1].includes('/jobs?') ? JSON.stringify([{ jobs: jobs() }]) : JSON.stringify(++reads === 1 ? run() : { ...run(), run_attempt: 3, status: 'in_progress', conclusion: null });
  assert.equal(checkReleasePlatforms(sha, { runId: 42, command: racing }).allowed, false);
});

test('HS2-5PEWKJ absent runs and malformed API data fail closed with no mutation', ROOT_TEST_OPTIONS, () => {
  const output = [];
  const command = (_program, args) => {
    assert.equal(args[0], 'api');
    assert.equal(args.some((value) => ['POST', 'PATCH', 'DELETE'].includes(value)), false);
    return JSON.stringify([{ workflow_runs: [] }]);
  };
  assert.equal(releasePlatformMain(['--sha', sha], { command, log: (line) => output.push(line) }), 1);
  assert.match(output.at(-1), /targets=all/);
  assert.throws(() => checkReleasePlatforms('HEAD', { command }));
  assert.throws(() => checkReleasePlatforms(sha, { runId: '../other', command }));
  assert.throws(() => checkReleasePlatforms(sha, { command: () => '{}' }), /paginated/);
  assert.throws(() => releasePlatformMain(['--sha', sha, '--skip-checks'], { command }));
});
