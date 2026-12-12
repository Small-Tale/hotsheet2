import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { exactCoveringRun } from './ci-gate.mjs';
import { completionPublicationMapping, integrationRecordPath, recordIntegration } from './integration-record.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const run = (program, args, cwd) =>
  execFileSync(program, args, { cwd, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
const git = (cwd, ...args) => run('git', args, cwd);

function fixture() {
  const root = mkdtempSync(join(tmpdir(), 'hs2-39d5ys-'));
  const repo = join(root, 'repo');
  const remote = join(root, 'remote.git');
  git(root, 'init', '-b', 'main', repo);
  git(repo, 'config', 'user.name', 'Synthetic Test');
  git(repo, 'config', 'user.email', 'test@invalid.example');
  writeFileSync(join(repo, 'seed'), 'seed\n');
  git(repo, 'add', 'seed');
  git(repo, 'commit', '-m', 'Seed');
  git(root, 'init', '--bare', '-b', 'main', remote);
  git(repo, 'remote', 'add', 'origin', remote);
  git(repo, 'push', 'origin', 'main');
  const base = git(repo, 'rev-parse', 'HEAD');
  return { root, repo, remote, base, dispose: () => rmSync(root, { recursive: true, force: true }) };
}

function commit(repo, name, content) {
  writeFileSync(join(repo, name), content);
  git(repo, 'add', name);
  git(repo, 'commit', '-m', `HS2-39D5YS Add ${name}`);
  return git(repo, 'rev-parse', 'HEAD');
}

const ticket = '@project-a/connection-a:ticket-123';

test('HS2-39D5YS records a reviewed rewritten source after remote main contains it', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    git(f.repo, 'switch', '-c', 'worker');
    const source = commit(f.repo, 'work', 'original\n');
    git(f.repo, 'switch', 'main');
    const shipping = commit(f.repo, 'work', 'corrected during integration\n');
    assert.notEqual(source, shipping);
    assert.throws(
      () =>
        recordIntegration({ project: f.repo, ticket, operation: 'handoff-1', source: [source], shipping: [shipping] }),
      /does not contain shipping/,
    );
    assert.equal(existsSync(integrationRecordPath(f.repo, ticket, 'handoff-1')), false);
    git(f.repo, 'push', 'origin', 'main');
    const first = recordIntegration({
      project: f.repo,
      ticket,
      operation: 'handoff-1',
      source: [source],
      shipping: [shipping],
    });
    assert.equal(first.replayed, false);
    assert.deepEqual(first.record.source_commits, [source]);
    assert.deepEqual(first.record.shipping_commits, [shipping]);
    assert.equal(first.record.remote_tip, shipping);
    const bytes = readFileSync(first.path, 'utf8');
    git(f.repo, 'branch', '-D', 'worker');
    git(f.repo, 'reflog', 'expire', '--expire=now', '--all');
    git(f.repo, 'gc', '--prune=now');
    assert.equal(git(f.repo, 'cat-file', '-t', source), 'commit');
    assert.equal(git(f.repo, 'rev-parse', `refs/hotsheet/integration-source/${source}`), source);
    assert.equal(
      recordIntegration({ project: f.repo, ticket, operation: 'handoff-1', source: [source], shipping: [shipping] })
        .replayed,
      true,
    );
    const other = join(f.root, 'other-worktree');
    git(f.repo, 'worktree', 'add', '-b', 'other', other);
    assert.equal(integrationRecordPath(other, ticket, 'handoff-1'), first.path);
    assert.equal(
      recordIntegration({ project: other, ticket, operation: 'handoff-1', source: [source], shipping: [shipping] })
        .replayed,
      true,
    );
    assert.equal(readFileSync(first.path, 'utf8'), bytes);
    assert.throws(
      () =>
        recordIntegration({ project: f.repo, ticket, operation: 'handoff-1', source: [source], shipping: [f.base] }),
      /different mapping/,
    );
    assert.throws(
      () =>
        recordIntegration({ project: f.repo, ticket, operation: 'handoff-1', source: [f.base], shipping: [shipping] }),
      /different mapping/,
    );
    assert.throws(() => git(f.repo, 'rev-parse', '--verify', `refs/hotsheet/integration-source/${f.base}`));
    assert.notEqual(
      integrationRecordPath(f.repo, ticket, 'handoff-1'),
      integrationRecordPath(f.repo, '@project-b/connection-a:ticket-123', 'handoff-1'),
    );
    assert.notEqual(
      integrationRecordPath(f.repo, ticket, 'handoff-1'),
      integrationRecordPath(f.repo, '@project-a/connection-a:group/repo#123', 'handoff-1'),
    );
  } finally {
    f.dispose();
  }
});

test('HS2-39D5YS records multiple source and shipping commits without duplicate operations', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const first = commit(f.repo, 'one', 'one\n');
    const second = commit(f.repo, 'two', 'two\n');
    git(f.repo, 'push', 'origin', 'main');
    const recorded = recordIntegration({
      project: f.repo,
      ticket,
      operation: 'merge-2',
      source: [first, second],
      shipping: [first, second],
    });
    assert.deepEqual(recorded.record.source_commits, [first, second]);
    assert.deepEqual(recorded.record.shipping_commits, [first, second]);
    assert.throws(
      () =>
        recordIntegration({ project: f.repo, ticket, operation: 'bad', source: [first, first], shipping: [second] }),
      /duplicate SHA/,
    );
    assert.throws(
      () =>
        recordIntegration({
          project: f.repo,
          ticket: '@unqualified',
          operation: 'bad',
          source: [first],
          shipping: [second],
        }),
      /qualified/,
    );
  } finally {
    f.dispose();
  }
});

test('HS2-RZ7DB9 binds a publication marker to one immutable mapping and one exact CI run', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    git(f.repo, 'switch', '-c', 'worker');
    const source = commit(f.repo, 'work', 'reviewed worker tree\n');
    git(f.repo, 'switch', 'main');
    const head = commit(f.repo, 'work', 'shipping tree\n');
    git(f.repo, 'push', 'origin', 'main');
    const binding = {
      intent: 'a'.repeat(40),
      operation: '01ARZ3NDEKTSV4RRFFQ69G5FB0',
      ticket: '@project-a/connection-a:01ARZ3NDEKTSV4RRFFQ69G5FB1',
      source: [source],
    };
    const marker = { target: 'refs/heads/main', head, completionIntent: binding };
    const { record } = recordIntegration({ project: f.repo, ...binding, shipping: [head] });
    const { intent, mapping } = completionPublicationMapping(marker, record);
    assert.equal(intent, binding.intent);
    assert.deepEqual(mapping.shipping_commits, [head]);
    assert.deepEqual(mapping.source_commits, [source]);
    for (const mismatch of [
      { ...binding, ticket: binding.ticket.replace('connection-a', 'connection-b') },
      { ...binding, operation: '01ARZ3NDEKTSV4RRFFQ69G5FB2' },
      { ...binding, source: [f.base] },
    ])
      assert.throws(() => completionPublicationMapping({ ...marker, completionIntent: mismatch }, record), /does not match/);
    assert.throws(() => completionPublicationMapping({ ...marker, head: f.base }, record), /does not match/);
    for (const malformed of [
      { ...binding, intent: 'not-an-oid' },
      { ...binding, ticket: '@project-a/connection-a:123' },
      { ...binding, source: [source, source] },
    ])
      assert.throws(() => completionPublicationMapping({ ...marker, completionIntent: malformed }));

    const covering = commit(f.repo, 'later', 'current CI tree\n');
    const green = {
      databaseId: 7,
      headBranch: 'main',
      headSha: covering,
      conclusion: 'success',
      status: 'completed',
      workflowName: 'CI',
      event: 'push',
      createdAt: '2026-12-01T10:00:00Z',
    };
    const proof = (candidate, covers = head) => exactCoveringRun({
      covers,
      runId: green.databaseId,
      run(binary, args) {
        if (binary === 'git')
          return spawnSync('git', args, { cwd: f.repo, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' });
        assert.deepEqual([binary, ...args.slice(0, 3)], ['gh', 'run', 'view', '7']);
        return { status: 0, stdout: JSON.stringify(candidate) };
      },
    });
    assert.deepEqual(proof(green), { green, covers: 'covered' });
    assert.equal(proof(green, source).covers, 'uncovered');
    assert.equal(proof(green, 'f'.repeat(40)).covers, 'unknown');
    for (const invalid of [{ conclusion: 'failure' }, { databaseId: 8 }, { headBranch: 'integration' }])
      assert.deepEqual(proof({ ...green, ...invalid }), { green: null, covers: null });
  } finally {
    f.dispose();
  }
});

test('HS2-RZ7DB9 checks the exact GitHub run owner before evaluating checked-out ancestry', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    git(f.repo, 'switch', '-c', 'unrelated');
    const unrelated = commit(f.repo, 'other', 'unrelated review\n');
    git(f.repo, 'switch', 'main');
    const publication = commit(f.repo, 'work', 'reviewed code\n');
    const covering = commit(f.repo, 'next', 'covering main tree\n');
    git(f.repo, 'push', 'origin', 'main');
    const repository = { identity: 'github.com:4912', slug: 'synthetic-owner/synthetic-repo', checkout: f.repo };
    const providerRun = {
      id: 747,
      repository: { id: 4912 },
      run_attempt: 2,
      name: 'CI',
      path: '.github/workflows/ci.yml',
      event: 'push',
      head_branch: 'main',
      head_sha: covering,
      status: 'completed',
      conclusion: 'success',
      created_at: '2026-12-01T10:00:00Z',
    };
    const proof = (candidate, covers = publication, override = repository) => exactCoveringRun({
      covers,
      runId: providerRun.id,
      repository: override,
      run(binary, args, options) {
        assert.equal(options.cwd, f.repo);
        if (binary === 'git')
          return spawnSync('git', args, { ...options, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' });
        assert.deepEqual([binary, ...args], [
          'gh', 'api', '--method', 'GET', '--hostname', 'github.com',
          'repos/synthetic-owner/synthetic-repo/actions/runs/747',
        ]);
        assert.equal(Object.hasOwn(options.env, 'GH_REPO'), false);
        return { status: 0, stdout: JSON.stringify(candidate) };
      },
    });
    const accepted = proof(providerRun);
    assert.equal(accepted.covers, 'covered');
    assert.equal(accepted.green.attempt, 2);
    assert.equal(accepted.green.databaseId, 747);
    assert.equal(accepted.green.repositoryIdentity, repository.identity);
    assert.equal(proof(providerRun, unrelated).covers, 'uncovered');
    assert.equal(proof(providerRun, 'f'.repeat(40)).covers, 'unknown');
    // HS2-556ABR: reviewed CI evidence still needs complete local history.
    for (const metadata of ['info/grafts', 'shallow']) {
      const path = git(f.repo, 'rev-parse', '--path-format=absolute', '--git-path', metadata);
      writeFileSync(path, '');
      assert.throws(() => proof(providerRun), /requires accessible history/);
      rmSync(path);
    }
    assert.equal(proof(providerRun).covers, 'covered');
    assert.throws(() => proof({ ...providerRun, repository: { id: 4913 } }), /different owning repository identity/);
    assert.throws(() => proof({ ...providerRun, repository: undefined }), /different owning repository identity/);
    assert.throws(() => proof(providerRun, publication, { ...repository, slug: 'unreviewed-route' }), /reviewed GitHub/);
    assert.throws(() => proof(providerRun, publication, { ...repository, checkout: '.' }), /reviewed GitHub/);
    for (const mismatch of [
      { id: 748 }, { run_attempt: 0 }, { name: 'Platforms' }, { path: '.github/workflows/unrelated.yml' },
      { event: 'pull_request' }, { head_branch: 'integration' }, { status: 'in_progress' }, { conclusion: 'failure' },
    ])
      assert.deepEqual(proof({ ...providerRun, ...mismatch }), { green: null, covers: null });
  } finally {
    f.dispose();
  }
});
