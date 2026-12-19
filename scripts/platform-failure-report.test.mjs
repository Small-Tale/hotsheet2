import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { summarizePlatformRun } from './platform-failure-report.mjs';
import { platformFailureKey, publishPlatformTickets, requirePlatformTicketKey } from './platform-failure-tickets.mjs';
import { BROWSER_SHARDS } from './platform-matrix.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const headSha = 'a'.repeat(40);
const target = 'windows-arm64';
const testName = 'hotsheet-server::example accepts a synthetic ticket';
const ok = (name) => ({ name, head_sha: headSha, status: 'completed', conclusion: 'success' });
const bad = (job, name) => ({
  ...job,
  conclusion: 'failure',
  steps: [{ name, status: 'completed', conclusion: 'failure' }],
});
const core = ok(target);
const browsers = Array.from({ length: BROWSER_SHARDS }, (_, i) =>
  ok(`${target} browsers (shard ${i + 1}/${BROWSER_SHARDS})`),
);
const reportJob = ok(`${target} browsers (merged report)`);
const allJobs = [core, ...browsers, reportJob];
const report = (runId, jobs, createdAt = new Date(Date.UTC(2026, 11, 13, 8, 0, Number(runId))).toISOString()) =>
  summarizePlatformRun({
    runId,
    createdAt,
    headSha,
    selection: target,
    jobs,
    testNames: () => [testName, '<private transcript>', '/private/tmp/do-not-copy', testName],
  });

test(
  'HS2-C6P32J uses stable target and step identities across workflow and browser shard names',
  ROOT_TEST_OPTIONS,
  () => {
    const jobs = [
      bad(core, 'Rust tests'),
      bad({ ...browsers[0], name: `Release / Platforms / ${browsers[0].name}` }, 'Run shard 1 of the full suite'),
      bad(browsers[1], 'Run shard 2 of the full suite'),
      bad({ ...ok('unrelated job') }, 'Rust tests'),
      bad({ ...browsers[2], head_sha: 'b'.repeat(40) }, 'Run shard 3 of the full suite'),
    ];
    const result = report(100, jobs);
    assert.deepEqual(result.passing, []);
    assert.deepEqual(
      result.failures.map(({ key, tests }) => [key, tests]),
      [
        [`platform-failure:${target}:core:rust-tests`, [testName]],
        [`platform-failure:${target}:browser:browser-tests`, [testName]],
      ],
    );
    assert.throws(() => report(100, [...jobs, jobs[0]]), /duplicate matrix job/u);
    assert.throws(() => report('bad-id', jobs, '2026-12-13T08:00:00Z'), /run id/u);
  },
);

test('HS2-C6P32J requires the complete successful target before proposing a recovery', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(report(101, allJobs).passing, [target]);
  assert.deepEqual(report(101, allJobs.slice(0, -1)).passing, []);
  for (const conclusion of ['cancelled', 'skipped']) {
    const result = report(101, [{ ...core, conclusion }, ...browsers, reportJob]);
    assert.deepEqual(result.passing, []);
    assert.deepEqual(result.failures, []);
  }
  const cancelledEarly = report(101, [{ ...core, status: 'in_progress', conclusion: 'failure' }]);
  assert.deepEqual(cancelledEarly.failures, []);
  assert.deepEqual(
    report(101, [{ ...core, conclusion: 'timed_out' }]).failures.map(({ step }) => step),
    ['Job failed'],
  );
});

test('HS2-C6P32J checks setup without displaying a credential', ROOT_TEST_OPTIONS, () => {
  assert.throws(() => requirePlatformTicketKey({}), /HOTSHEET_PLATFORM_TICKET_STORE_SSH_KEY/u);
  assert.doesNotThrow(() => requirePlatformTicketKey({ HOTSHEET_PLATFORM_TICKET_STORE_SSH_KEY: 'synthetic value' }));
});

test('HS2-C6P32J reports after the matrix and scopes the ticket-store checkout', ROOT_TEST_OPTIONS, () => {
  const workflow = readFileSync(new URL('../.github/workflows/platforms.yml', import.meta.url), 'utf8');
  const reporter = workflow.split('\n  failure-tickets:\n')[1] ?? '';
  assert.match(reporter, /needs: \[plan, intel-gpu, core, browsers, browsers-macos, browser-report, tauri\]/u);
  assert.match(reporter, /always\(\) && !cancelled\(\).*github\.repository == 'Small-Tale\/hotsheet2'/u);
  assert.match(reporter, /git merge-base --is-ancestor "\$GITHUB_SHA" HEAD/u);
  assert.match(reporter, /git checkout --detach "\$GITHUB_SHA"/u);
  assert.match(reporter, /repository: Small-Tale\/hotsheet2\.hs2/u);
  assert.match(reporter, /--locked -p hotsheet-cli --bin hotsheet-cli/u);
  assert.match(reporter, /attempts\/\$GITHUB_RUN_ATTEMPT\/jobs/u);
  assert.doesNotMatch(reporter, /contents: write|actions: write/u);
});

test('HS2-C6P32J prepares ticket updates from identifier-only JUnit evidence', ROOT_TEST_OPTIONS, (t) => {
  const root = mkdtempSync(join(tmpdir(), 'hs2-platform-evidence-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const jobs = join(root, 'jobs.json');
  const output = join(root, 'updates.json');
  const artifact = join(root, `platform-reports-${target}`, 'target', 'nextest', 'default');
  mkdirSync(artifact, { recursive: true });
  writeFileSync(
    join(artifact, 'junit.xml'),
    '<testsuites><testcase classname="hotsheet-server::probe" name="synthetic_case">' +
      '<failure message="sensitive synthetic body">discard log content</failure></testcase></testsuites>',
  );
  writeFileSync(jobs, JSON.stringify([{ jobs: [bad(core, 'Rust tests')] }]));
  const result = spawnSync(
    process.execPath,
    [
      fileURLToPath(new URL('./platform-failure-report.mjs', import.meta.url)),
      'prepare',
      '101',
      '2026-12-13T08:00:01Z',
      headSha,
      target,
      jobs,
      root,
      output,
    ],
    { encoding: 'utf8', env: withoutGitRepositoryEnv(process.env) },
  );
  assert.equal(result.status, 0, result.stderr);
  const prepared = readFileSync(output, 'utf8');
  assert.deepEqual(JSON.parse(prepared).failures[0].tests, ['hotsheet-server::probe synthetic_case']);
  assert.doesNotMatch(prepared, /sensitive synthetic body|discard log content/u);
});

const fixtureBinary = process.env.HOTSHEET_PLATFORM_TEST_CLI;
const builtCli = fileURLToPath(
  new URL(`../target/debug/hotsheet-cli${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url),
);
const cli = fixtureBinary ? resolve(fixtureBinary) : builtCli;

test(
  'HS2-C6P32J files, updates, and recovers real tickets across fast-forward races',
  {
    ...ROOT_TEST_OPTIONS,
    timeout: 180_000,
    skip: existsSync(cli) ? false : 'Build hotsheet-cli to exercise a real ticket store',
  },
  (t) => {
    const root = mkdtempSync(join(tmpdir(), 'hs2-platform-report-test-'));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const transport = join(root, 'transport');
    const rival = join(root, 'rival');
    const seed = join(root, 'seed');
    const remote = join(root, 'store.git');
    const home = join(root, 'home');
    const gitConfig = join(root, 'gitconfig');
    writeFileSync(gitConfig, '');
    const env = withoutGitRepositoryEnv(
      Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('HOTSHEET_'))),
    );
    Object.assign(env, {
      HOTSHEET_HOME: home,
      HOTSHEET_NATIVE_SECRETS: 'deny',
      GIT_CONFIG_NOSYSTEM: '1',
      GIT_CONFIG_GLOBAL: gitConfig,
      GIT_AUTHOR_NAME: 'Synthetic Platform CI',
      GIT_AUTHOR_EMAIL: 'synthetic@example.invalid',
      GIT_COMMITTER_NAME: 'Synthetic Platform CI',
      GIT_COMMITTER_EMAIL: 'synthetic@example.invalid',
    });
    const command = (file, args) => {
      const outcome = spawnSync(file, args, { cwd: root, env, encoding: 'utf8', timeout: 20_000 });
      assert.equal(outcome.status, 0, outcome.stderr);
      return outcome.stdout.trim();
    };
    const git = (...args) => command('git', args);
    command(cli, ['init', '--standalone', '--at', seed, '--prefix', 'PLAT']);
    git('-C', seed, 'branch', '-M', 'main');
    git('-C', seed, 'add', '.gitattributes', '.gitignore', 'hotsheet-store.json');
    git('-C', seed, 'commit', '-m', 'Initialize the synthetic ticket store');
    git('clone', '--bare', seed, remote);
    git('clone', remote, transport);
    const publish = (result) =>
      publishPlatformTickets({ report: result, checkout: transport, cli, acceptFixtureRemote: true });
    const head = () => git('--git-dir', remote, 'rev-parse', 'refs/heads/main');
    const ticketFiles = () => git('--git-dir', remote, 'ls-tree', '-r', '--name-only', 'main', 'tickets').split('\n');
    const firstFailure = report(100, [bad(core, 'Rust tests')]);
    const replay = { created: 0, updated: 0, recovered: 0 };
    assert.throws(
      () => publishPlatformTickets({ report: firstFailure, checkout: transport, cli }),
      /authorized Small-Tale/u,
    );
    assert.deepEqual(publish(firstFailure), { ...replay, created: 1 });
    const created = head();
    assert.deepEqual(publish(firstFailure), replay);
    assert.equal(head(), created);
    assert.deepEqual(publish(report(102, [bad(core, 'Rust tests')])), { ...replay, updated: 1 });
    assert.deepEqual(publish(report(103, [core])), replay);
    assert.deepEqual(publish(report(101, allJobs)), replay);
    assert.deepEqual(publish(report(110, allJobs, '2026-12-13T08:00:00Z')), replay);
    assert.deepEqual(publish(report(104, allJobs)), { ...replay, recovered: 1 });
    const recovered = head();
    assert.deepEqual(publish(report(105, allJobs)), replay);
    assert.equal(head(), recovered);
    assert.equal(ticketFiles().length, 1);
    const ticket = () => git('--git-dir', remote, 'show', `main:${ticketFiles()[0]}`);
    assert.match(ticket(), /status: not_started/u);
    assert.match(ticket(), /priority: high/u);
    assert.match(ticket(), /actor: system/u);
    assert.match(ticket(), /platform-ci-event:104:recovery/u);
    assert.match(ticket(), /accepts a synthetic ticket/u);
    assert.doesNotMatch(ticket(), /private transcript|do-not-copy/u);

    // Another writer reports the same run after this checkout read main and before its first push.
    git('clone', remote, rival);
    git('-C', rival, 'remote', 'remove', 'origin');
    const race = report(106, [bad(core, 'Build native fixtures')]);
    const marker = `<!-- platform-ci-event:${race.runId}:failure:${race.runAt} -->`;
    const key = platformFailureKey(target, 'core', 'Build native fixtures');
    command(cli, [
      '-C',
      rival,
      'new',
      'Rival platform report',
      '--details',
      marker,
      '--tag',
      'platform-ci',
      '--tag',
      target,
      '--tag',
      key,
      '--actor-role',
      'system',
      '--actor-id',
      'platform-ci',
    ]);
    const rivalHead = git('-C', rival, 'rev-parse', 'HEAD');
    git('-C', rival, 'push', remote, 'HEAD:refs/heads/race-fixture');
    const hooks = join(root, 'hooks');
    mkdirSync(hooks);
    git('-C', transport, 'config', 'core.hooksPath', hooks);
    writeFileSync(
      join(hooks, 'pre-push'),
      `#!/bin/sh\nif [ ! -e '${join(root, 'raced')}' ]; then\n  git --git-dir='${remote}' update-ref refs/heads/main ${rivalHead}\n  touch '${join(root, 'raced')}'\nfi\n`,
      { mode: 0o755 },
    );
    assert.deepEqual(publish(race), replay);
    assert.equal(head(), rivalHead);
    assert.equal(ticketFiles().length, 2);
  },
);
