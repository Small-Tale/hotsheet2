import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, rmSync, mkdirSync, readFileSync, realpathSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { cleanup, command } from './verified-worktree-cleanup.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

// HS2-K7W2N0: every temp root this file creates is removed when the file's tests finish.
const tempRoots = [];
after(() => {
  for (const root of tempRoots) rmSync(root, { recursive: true, force: true });
});
const tempRoot = (prefix) => {
  const root = mkdtempSync(join(tmpdir(), prefix));
  tempRoots.push(root);
  return root;
};

const slug = 'HS2-HR3ZX4';
const native = '01M00000000000000000000000';
const nextNative = '01M00000000000000000000001';
const connection = 'synthetic-store';
const projectId = 'synthetic-checkout';

function git(cwd, ...args) {
  const result = spawnSync('git', args, { cwd, encoding: 'utf8', env: withoutGitRepositoryEnv(process.env) });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trim();
}

function fixture({ cherryPick = false, batch = false, superseded = false, differentReplayPatch = false,
  retiredFindings = false, findings = false, retiredCode = false, retiredCodeSibling = false, restack = false,
  sourceContent = 'synthetic ticket\n', shippedContent = undefined } = {}) {
  const root = tempRoot('hs2-hr3zx4-');
  const project = join(root, 'project'),
    store = join(root, 'store'),
    remote = join(root, 'remote.git');
  mkdirSync(project);
  mkdirSync(store);
  git(project, 'init', '-b', 'main');
  git(project, 'config', 'user.name', 'Synthetic Test');
  git(project, 'config', 'user.email', 'synthetic@example.invalid');
  writeFileSync(join(project, 'base.txt'), 'synthetic\n');
  writeFileSync(join(project, '.gitignore'), 'target/\n');
  const smokeStages = [
    { cwd: '.', command: 'cargo fmt --all --check' },
    { cwd: 'clients/web', command: 'npm run format:sources:check' },
    { cwd: 'clients/web', command: 'npm run lint:web' },
    { cwd: 'clients/web', command: 'npm run typecheck' },
  ];
  mkdirSync(join(project, 'scripts'));
  writeFileSync(join(project, 'scripts/gate-smoke.json'), JSON.stringify({ stages: smokeStages }));
  git(project, 'add', 'base.txt', '.gitignore', 'scripts/gate-smoke.json');
  git(project, 'commit', '-m', 'Synthetic base');
  // HS2-E6NFF6: name the bare remote's HEAD; CI's Git defaults to `master`, so a clone of an
  // unnamed remote would check out no branch.
  git(root, 'init', '--bare', '-b', 'main', remote);
  git(project, 'remote', 'add', 'origin', remote);
  git(project, 'push', '-u', 'origin', 'main');
  const branch = slug.toLowerCase();
  const worktree = join(project, '.claude', 'worktrees', branch);
  mkdirSync(join(project, '.claude', 'worktrees'), { recursive: true });
  git(project, 'worktree', 'add', '-b', branch, worktree);
  if (!findings) {
    writeFileSync(join(worktree, 'ticket.txt'), sourceContent);
    git(worktree, 'add', 'ticket.txt');
    git(worktree, 'commit', '-m', `${slug} Add synthetic change`);
  }
  const source = git(worktree, 'rev-parse', 'HEAD');
  let replacement = null;
  if (superseded) {
    const replay = join(project, '.claude', 'worktrees', `${branch}-replay`);
    git(project, 'worktree', 'add', '-b', `${branch}-replay`, replay, `${source}^`);
    if (differentReplayPatch) {
      writeFileSync(join(replay, 'ticket.txt'), 'different synthetic change\n');
      git(replay, 'add', 'ticket.txt');
    } else git(replay, 'cherry-pick', '-n', source);
    git(replay, 'commit', '-m', `${slug} Replay synthetic change`);
    replacement = git(replay, 'rev-parse', 'HEAD');
  }
  let unrelated = null;
  if (restack) {
    // HS2-9KY275: another ticket lands first, so the ticket's commit is restacked onto a
    // moved main and ships with a new commit id and tree.
    writeFileSync(join(project, 'other.txt'), 'synthetic other ticket\n');
    git(project, 'add', 'other.txt');
    git(project, 'commit', '-m', 'HS2-OTHER1 Land another synthetic change');
    unrelated = git(project, 'rev-parse', 'HEAD');
    if (shippedContent === undefined) git(project, 'cherry-pick', branch);
    else {
      // HS2-EA6DWX: the restack shipped a different version of the ticket's change.
      writeFileSync(join(project, 'ticket.txt'), shippedContent);
      git(project, 'add', 'ticket.txt');
      git(project, 'commit', '-m', `${slug} Add synthetic change`);
    }
  } else if (cherryPick) {
    git(project, 'cherry-pick', '-n', branch);
    git(project, 'commit', '-m', `${slug} Integrate synthetic change`);
  } else git(project, 'merge', '--ff-only', branch);
  git(project, 'push', 'origin', 'main');
  const shipping = git(project, 'rev-parse', 'HEAD');
  const tree = git(project, 'rev-parse', 'HEAD^{tree}');
  const common = git(project, 'rev-parse', '--path-format=absolute', '--git-common-dir');
  const gateDir = git(worktree, 'rev-parse', '--path-format=absolute', '--git-path', 'hotsheet-root-gate');
  const gate = join(gateDir, tree);
  mkdirSync(gateDir);
  writeFileSync(gate, `${tree}\n`);
  const integratorGate = join(common, 'hotsheet-root-gate', tree);
  mkdirSync(join(common, 'hotsheet-root-gate'));
  writeFileSync(integratorGate, `${tree}\n`);
  const smokeChecks = [
    'cargo fmt --all --check',
    'clients/web npm run format:sources:check',
    'npm run lint:web',
    'npm run typecheck',
  ];
  const receiptKey = 'a'.repeat(64);
  const receiptPath = join(common, 'hotsheet-local-gate', `${receiptKey}.json`);
  const smokeReceipt = {
    key: receiptKey,
    tree,
    tier: 'smoke',
    profile: { smoke: true },
    selected: smokeStages.map((stage) => stage.command),
    results: smokeStages.map((stage) => ({ ...stage, status: 0 })),
  };
  if (batch) {
    const gateCheckout = join(project, '.claude', 'worktrees', 'synthetic-integrator');
    git(project, 'worktree', 'add', '-b', 'synthetic-integrator', gateCheckout, shipping);
    assert.equal(git(gateCheckout, 'rev-parse', '--git-common-dir'), common);
    mkdirSync(join(common, 'hotsheet-local-gate'));
    writeFileSync(receiptPath, JSON.stringify(smokeReceipt));
    // The primary checkout is deliberately dirty; the clean integration worktree ran the gate.
    writeFileSync(join(project, 'unrelated-local-edit.txt'), 'preserve\n');
  }
  const batchEntry = {
    state: 'green',
    main_commit: shipping,
    smoke_checks: smokeChecks,
    tickets: [{ assignment: superseded ? 'replacement' : 'operation', ticket: { connection_id: connection, native_id: native }, source_commit: replacement ?? source, shipping_commits: [shipping] }],
  };
  const extraBatches = {};
  let claim = false,
    phase = 'done',
    handles = false,
    failBranchOnce = false;
  let workerRefilled = false,
    ciConclusion = 'success',
    ticketStatus = 'completed',
    handoffCommit = source;
  const note = (heading, text, id = 'synthetic') => `<!-- hotsheet:note:begin ${id} created_at: 2026-11-09T00:00:00Z -->\n## ${heading}\n${text}\n<!-- hotsheet:note:end -->`;
  let notes = findings ? [
    note('Findings handoff', `Assignment operation; clean source base ${source}; matching capture after.png`, 'findings-note'),
    note('Review and completion', 'Reviewed the after.png capture and completed findings', 'review-note')
      .replace('00:00:00Z', '00:01:00Z'),
  ] : retiredCode ? [
    note('Integration handoff', `Assignment operation; commit ${source}; worktree ${realpathSync(worktree)}`),
    note('Review return', `Reviewed assignment operation at ${source}`, 'review-note'),
    note('Coordination retirement', `assignment operation; code commit ${source}; recovery or review-return note review-note`),
  ] : superseded ? [
    note('Integration handoff', `Assignment operation; branch ${branch}; commit ${source}; worktree ${realpathSync(worktree)}`),
    note('Replacement worker assignment', `Assignment: replacement; original ${source}; old assignment blocked and marked done`),
    note('Integration handoff', `Assignment replacement; commit ${replacement}; prior ${source}`),
  ] : retiredFindings ? [
    note('Findings handoff', 'Assignment old-findings; original findings', 'findings-note'),
    note('Review return', 'Reviewed findings handoff old-findings at base; original findings note findings-note', 'review-note'),
    note('Worker assignment: reviewed correction', 'Operation operation supersedes old-findings, review-returned with note review-note'),
    note('Coordination retirement', 'assignment: old-findings; handoff evidence: findings note findings-note; recovery or review-return note: review-note'),
  ] : [];
  if (retiredCodeSibling) notes.push(
    note('Review return', `Reviewed assignment sibling at ${source}`, 'sibling-review'),
    note('Coordination retirement', `assignment sibling; code commit ${source}; recovery or review-return note sibling-review`),
  );
  let oldTransitions = retiredCode ? [
    { kind: 'review_return', at: '2026-11-09T00:01:00Z', actor: { role: 'integrator' } },
    { kind: 'done', at: '2026-11-09T00:04:00Z', actor: { role: 'integrator' } },
  ] : superseded ? [
    { kind: 'blocked', at: '2026-11-09T00:00:00Z', actor: { role: 'worker' } },
    { kind: 'done', at: '2026-11-09T00:01:00Z', actor: { role: 'integrator' } },
  ] : [];
  let extraReplacement = false;
  let retiredPhase = 'done', retiredRecovery = 'review-note', ciHead = shipping;
  let ciUpdatedAt = '2026-11-09T00:02:00Z';
  let ciCreatedAt = '2026-11-09T00:00:00Z';
  let ciStatus = 'completed';
  // HS2-9KY275: a project strategy other than CI First by default; null makes the resolver fail.
  let strategy = { preset: 'risk-guided', source: 'project', push_without_receipt: false };
  let ticketTags = [];
  const strategyCalls = [];
  const run = (binary, args, cwd, input) => {
    if (binary === 'hotsheet-cli') {
      if (args.includes('development-strategy-resolve')) {
        strategyCalls.push(args);
        return strategy
          ? { status: 0, stdout: JSON.stringify(strategy), stderr: '' }
          : { status: 2, stdout: '', stderr: 'synthetic resolver unavailable' };
      }
      if (args.includes('show'))
        return { status: 0, stdout: `---\nid: ${native}\nslug: ${slug}\nstatus: ${ticketStatus}\n${ticketTags.length ? `tags:\n${ticketTags.map((tag) => `- ${tag}\n`).join('')}` : ''}attachments:\n- id: synthetic-capture\n  filename: after.png\n---\n${notes.join('\n')}`, stderr: '' };
      if (args.includes('resolve'))
        return {
          status: 0,
          stdout: JSON.stringify({
            id: projectId,
            sources: [{ provider: 'git', locator: store, connection_id: connection }],
          }),
          stderr: '',
        };
      if (args.includes('status'))
        return {
          status: 0,
          stdout: JSON.stringify({
            state: {
              assignments: {
                ...(retiredCodeSibling ? { sibling: {
                  id: 'sibling', phase: 'done', recovery_note: 'sibling-review',
                  handoff: { kind: 'code', commit: source },
                  ticket: { connection_id: connection, native_id: native }, worker: 'worker',
                  transitions: [
                    { kind: 'review_return', at: '2026-11-09T00:01:30Z', actor: { role: 'integrator' } },
                    { kind: 'done', at: '2026-11-09T00:04:00Z', actor: { role: 'integrator' } },
                  ],
                } } : {}),
                ...(retiredFindings ? {
                  'old-findings': {
                    id: 'old-findings', phase: retiredPhase, recovery_note: retiredRecovery,
                    handoff: { kind: 'findings', note_id: 'findings-note' },
                    ticket: { connection_id: connection, native_id: native }, worker: 'worker',
                    transitions: [
                      { kind: 'handoff', at: '2026-11-09T00:00:00Z', actor: { role: 'worker' } },
                      { kind: 'review_return', at: '2026-11-09T00:01:00Z', actor: { role: 'integrator' } },
                      { kind: 'done', at: '2026-11-09T00:04:00Z', actor: { role: 'integrator' } },
                    ],
                  },
                } : {}),
                ...(phase === null
                  ? {}
                  : {
                      operation: {
                        id: 'operation',
                        phase,
                        handoff: findings ? { kind: 'findings', note_id: 'findings-note' } :
                          superseded && !retiredCode ? null : { kind: 'code', commit: handoffCommit },
                        recovery_note: retiredCode ? retiredRecovery : null,
                        ticket: { connection_id: connection, native_id: native },
                        worker: 'worker',
                        transitions: retiredFindings ? [{ kind: 'offered', at: '2026-11-09T00:02:00Z' }] : oldTransitions,
                      },
                    }),
                ...(retiredFindings && extraReplacement ? { another: {
                  id: 'another', phase: 'done', handoff: { kind: 'code', commit: source },
                  ticket: { connection_id: connection, native_id: native }, worker: 'worker',
                  transitions: [{ kind: 'offered', at: '2026-11-09T00:03:00Z' }],
                } } : {}),
                ...(superseded ? {
                  replacement: {
                    id: 'replacement', phase: 'done', handoff: { kind: 'code', commit: replacement },
                    ticket: { connection_id: connection, native_id: native }, worker: 'worker',
                    transitions: [{ kind: 'offered', at: '2026-11-09T00:02:00Z' }],
                  },
                  ...(extraReplacement ? { another: {
                    id: 'another', phase: 'done', handoff: { kind: 'code', commit: replacement },
                    ticket: { connection_id: connection, native_id: native }, worker: 'worker',
                    transitions: [{ kind: 'offered', at: '2026-11-09T00:03:00Z' }],
                  } } : {}),
                } : {}),
                ...(workerRefilled
                  ? {
                      later: {
                        id: 'later',
                        phase: 'accepted',
                        ticket: { connection_id: connection, native_id: nextNative },
                        worker: 'worker',
                      },
                    }
                  : {}),
              },
              workers: workerRefilled ? { worker: { expires_at: Date.now() / 1000 + 3600 } } : {},
            },
            live_claims: [
              ...(claim ? [{ ticket: { connection_id: connection, native_id: native } }] : []),
              ...(workerRefilled ? [{ ticket: { connection_id: connection, native_id: nextNative } }] : []),
            ],
          }),
          stderr: '',
        };
      if (args.includes('batch-status'))
        return { status: 0, stdout: JSON.stringify({ batches: batch ? { synthetic: batchEntry, ...extraBatches } : {} }), stderr: '' };
    }
    if (binary === 'gh')
      return {
        status: 0,
        stdout: JSON.stringify([
          {
            databaseId: 1,
            headSha: ciHead,
            headBranch: 'main',
            event: 'push',
            workflowName: 'CI',
            status: ciStatus,
            conclusion: ciStatus === 'completed' ? ciConclusion : '',
            createdAt: ciCreatedAt,
            updatedAt: ciUpdatedAt,
            url: 'https://example.invalid/1',
          },
        ]),
        stderr: '',
      };
    if (binary === 'lsof') return { status: handles ? 0 : 1, stdout: handles ? 'synthetic process\n' : '', stderr: '' };
    if (binary === 'git' && args[0] === 'update-ref' && args[1] === '-d' && args[2]?.startsWith('refs/heads/') &&
      failBranchOnce) {
      failBranchOnce = false;
      return { status: 1, stdout: '', stderr: 'synthetic interruption after worktree removal' };
    }
    return command(binary, args, cwd, input);
  };
  const options = { project, store, worktree, ticket: slug, shipping };
  return {
    root,
    project,
    store,
    worktree,
    branch,
    source,
    replacement,
    shipping,
    common,
    options,
    run,
    claim: (value) => {
      claim = value;
    },
    phase: (value) => {
      phase = value;
    },
    handles: (value) => {
      handles = value;
    },
    interrupt: () => {
      failBranchOnce = true;
    },
    refilled: (value) => {
      workerRefilled = value;
    },
    ci: (value) => {
      ciConclusion = value;
    },
    ciStatus: (value) => {
      ciStatus = value;
    },
    strategy: (value) => {
      strategy = value;
    },
    tags: (value) => {
      ticketTags = value;
    },
    strategyCalls,
    unrelated,
    ciHead: (value, createdAt = '2026-11-09T00:02:00Z', updatedAt = createdAt) => {
      ciHead = value;
      ciCreatedAt = createdAt;
      ciUpdatedAt = updatedAt;
    },
    status: (value) => {
      ticketStatus = value;
    },
    handoff: (value) => {
      handoffCommit = value;
    },
    notes: (value) => { notes = value; },
    oldTransitions: (value) => { oldTransitions = value; },
    extraReplacement: (value) => { extraReplacement = value; },
    retiredPhase: (value) => { retiredPhase = value; },
    retiredRecovery: (value) => { retiredRecovery = value; },
    gate,
    integratorGate,
    receiptPath,
    smokeReceipt,
    batchEntry,
    addBatch: (id, entry) => { extraBatches[id] = entry; },
  };
}

test('HS2-GYSR6T requires the exact linked worktree gate receipt', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  unlinkSync(f.gate);
  assert.throws(() => cleanup(f.options, { run: f.run }), /gate in this worktree/);
  assert.equal(existsSync(f.worktree), true);
});

test('HS2-GYSR6T requires the integrator receipt for a reviewed handoff', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  unlinkSync(f.integratorGate);
  assert.throws(() => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }), /gate in the integrator/);
  assert.equal(existsSync(f.worktree), true);
});

test('HS2-HR3ZX4 removes only a clean verified direct worktree and branch', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  mkdirSync(join(f.worktree, 'target'));
  writeFileSync(join(f.worktree, 'target', 'build-output'), 'synthetic build output\n');
  const result = cleanup(f.options, { run: f.run });
  assert.equal(result.state, 'removed');
  assert.ok(result.reclaimedBytes >= 0);
  assert.equal(existsSync(f.worktree), false);
  assert.equal(command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status, 1);
  assert.equal(cleanup(f.options, { run: f.run }).state, 'already_removed');
});

test('HS2-JBDXTP refuses removal when another checkout uses the retiring Rust target', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  const target = join(f.worktree, 'target');
  mkdirSync(target);
  const consumer = join(f.root, 'consumer with spaces');
  git(f.project, 'worktree', 'add', '--detach', consumer);
  symlinkSync(target, join(consumer, 'target'), 'junction');
  for (const dryRun of [true, false]) {
    assert.throws(() => cleanup({ ...f.options, dryRun }, { run: f.run }), /another registered worktree depends/);
  }
  assert.equal(existsSync(target), true);
  assert.equal(git(f.project, 'rev-parse', f.branch), f.source);
  assert.equal(existsSync(join(f.common, 'hotsheet-worktree-cleanup')), false);
});

test('HS2-JBDXTP finds an intermediate checkout even when the final dependency is elsewhere', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  const consumer = join(f.root, 'consumer');
  git(f.project, 'worktree', 'add', '--detach', consumer);
  mkdirSync(join(consumer, 'clients', 'web'), { recursive: true });
  const outside = join(f.root, 'independent dependencies');
  mkdirSync(outside);
  writeFileSync(join(outside, 'package.txt'), 'synthetic dependency\n');

  const bridge = join(f.root, 'dependency bridge');
  mkdirSync(join(f.worktree, 'target'));
  symlinkSync(join(f.worktree, 'target'), bridge, 'junction');
  symlinkSync(outside, join(f.worktree, 'target', 'packages'), 'junction');
  const dependency = join(consumer, 'clients', 'web', 'node_modules');
  symlinkSync(join(bridge, 'packages'), dependency, 'junction');

  assert.equal(realpathSync(dependency), realpathSync(outside));
  assert.throws(() => cleanup(f.options, { run: f.run }), /another registered worktree depends/);
  assert.equal(git(f.project, 'rev-parse', f.branch), f.source);
  unlinkSync(dependency);
  symlinkSync(outside, dependency, 'junction');
  const spike = join(consumer, 'spikes', 'kerf-webawesome');
  mkdirSync(spike, { recursive: true });
  const spikeDependency = join(spike, 'node_modules');
  symlinkSync(join(bridge, 'packages'), spikeDependency, 'junction');
  assert.throws(() => cleanup(f.options, { run: f.run }), /kerf-webawesome/);
  unlinkSync(spikeDependency);
  assert.equal(cleanup(f.options, { run: f.run }).state, 'removed');
  assert.equal(readFileSync(join(dependency, 'package.txt'), 'utf8'), 'synthetic dependency\n');
  assert.equal(existsSync(f.worktree), false);
});

test('HS2-HR3ZX4 refuses dirty, locked, claimed, active, and unmerged worktrees', ROOT_TEST_OPTIONS, () => {
  for (const condition of [
    'dirty',
    'locked',
    'claim',
    'handoff',
    'handles',
    'unmerged',
    'gate',
    'ci',
    'open',
  ]) {
    const f = fixture();
    f.phase(null);
    if (condition === 'dirty') writeFileSync(join(f.worktree, 'untracked.txt'), 'preserve\n');
    if (condition === 'locked') git(f.project, 'worktree', 'lock', f.worktree);
    if (condition === 'claim') f.claim(true);
    if (condition === 'handoff') f.phase('ci');
    if (condition === 'handles') f.handles(true);
    if (condition === 'gate') unlinkSync(f.gate);
    if (condition === 'ci') f.ci('failure');
    if (condition === 'open') f.status('started');
    if (condition === 'unmerged') {
      writeFileSync(join(f.worktree, 'later.txt'), 'not shipped\n');
      git(f.worktree, 'add', 'later.txt');
      git(f.worktree, 'commit', '-m', `${slug} Add unshipped change`);
    }
    assert.throws(
      () => cleanup(f.options, { run: f.run }),
      /worktree|claim|handoff|process|source commit|gate|CI|ticket|worker/i,
      condition,
    );
    assert.equal(existsSync(f.worktree), true, condition);
    assert.equal(command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status, 0);
  }
});

test('HS2-HR3ZX4 requires a durable record for a reviewed operation', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  assert.throws(
    () => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }),
    /integration record is missing/,
  );
  assert.equal(existsSync(f.worktree), true);
});

test('HS2-HR3ZX4 verifies a cherry-picked handoff record and exact reviewed branch', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true });
  unlinkSync(f.gate);
  const qualified = `@${projectId}/${connection}:${native}`;
  const recordDir = join(f.common, 'hotsheet-integrations', createHash('sha256').update(qualified).digest('hex'));
  mkdirSync(recordDir, { recursive: true });
  writeFileSync(join(recordDir, 'operation.json'), JSON.stringify({
    version: 1,
    operation: 'operation',
    branch: 'main',
    ticket: { project_id: projectId, connection_id: connection, native_id: native },
    source_commits: [f.source],
    shipping_commits: [f.shipping],
  }));
  const proposalDir = join(f.common, 'hotsheet-ci-proposals');
  mkdirSync(proposalDir);
  const proposal = {
    operation: 'operation',
    slug,
    sourceWorktree: f.worktree,
    sourceBranch: f.branch,
    sourceCommit: f.source,
    integrated: f.shipping,
    ticket: { connection_id: connection, native_id: native },
  };
  writeFileSync(
    join(proposalDir, 'operation.json'),
    JSON.stringify({ record: { ...proposal, sourceBranch: 'wrong-branch' } }),
  );
  git(f.project, 'update-ref', `refs/hotsheet/integration-source/${f.source}`, f.source);
  assert.throws(
    () => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }),
    /reviewed handoff does not map/,
  );
  assert.equal(existsSync(f.worktree), true);
  writeFileSync(join(proposalDir, 'operation.json'), JSON.stringify({ record: proposal }));
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
});

function recordReviewedHandoff(f, { proposal = true } = {}) {
  const qualified = `@${projectId}/${connection}:${native}`;
  const recordDir = join(f.common, 'hotsheet-integrations', createHash('sha256').update(qualified).digest('hex'));
  mkdirSync(recordDir, { recursive: true });
  writeFileSync(
    join(recordDir, 'operation.json'),
    JSON.stringify({
      version: 1,
      operation: 'operation',
      branch: 'main',
      ticket: { project_id: projectId, connection_id: connection, native_id: native },
      source_commits: [f.source],
      shipping_commits: [f.shipping],
    }),
  );
  if (proposal) {
    const proposalDir = join(f.common, 'hotsheet-ci-proposals');
    mkdirSync(proposalDir, { recursive: true });
    writeFileSync(join(proposalDir, 'operation.json'), JSON.stringify({ record: {
      operation: 'operation', slug, sourceWorktree: f.worktree, sourceBranch: f.branch,
      sourceCommit: f.source, integrated: f.shipping,
      ticket: { connection_id: connection, native_id: native },
    } }));
  }
  git(f.project, 'update-ref', `refs/hotsheet/integration-source/${f.source}`, f.source);
}

function recordSupersededReplay(f) {
  const qualified = `@${projectId}/${connection}:${native}`;
  const recordDir = join(f.common, 'hotsheet-integrations', createHash('sha256').update(qualified).digest('hex'));
  mkdirSync(recordDir, { recursive: true });
  writeFileSync(join(recordDir, 'replacement.json'), JSON.stringify({
    version: 1, operation: 'replacement', branch: 'main',
    ticket: { project_id: projectId, connection_id: connection, native_id: native },
    source_commits: [f.replacement], shipping_commits: [f.shipping],
  }));
  git(f.project, 'update-ref', `refs/hotsheet/integration-source/${f.replacement}`, f.replacement);
}

test('HS2-HQD4QZ removes a reviewed superseded source only after its exact replay shipped', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true, superseded: true });
  recordSupersededReplay(f);
  unlinkSync(f.integratorGate);
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
  assert.equal(existsSync(f.worktree), false);
  assert.equal(git(f.project, 'rev-parse', `refs/hotsheet/integration-source/${f.source}`), f.source);
});

test('HS2-HQD4QZ refuses ambiguous or unlinked superseded replays', ROOT_TEST_OPTIONS, () => {
  for (const tamper of ['notes', 'transition', 'ambiguous', 'record', 'patch', 'batch', 'receipt', 'claim', 'handles', 'dirty']) {
    const f = fixture({ cherryPick: true, batch: true, superseded: true, differentReplayPatch: tamper === 'patch' });
    recordSupersededReplay(f);
    if (tamper === 'notes') f.notes([]);
    if (tamper === 'transition') f.oldTransitions([]);
    if (tamper === 'ambiguous') f.extraReplacement(true);
    if (tamper === 'record') unlinkSync(join(f.common, 'hotsheet-integrations',
      createHash('sha256').update(`@${projectId}/${connection}:${native}`).digest('hex'), 'replacement.json'));
    if (tamper === 'batch') f.batchEntry.state = 'red';
    if (tamper === 'receipt') unlinkSync(f.receiptPath);
    if (tamper === 'claim') f.claim(true);
    if (tamper === 'handles') f.handles(true);
    if (tamper === 'dirty') writeFileSync(join(f.worktree, 'untracked.txt'), 'synthetic\n');
    assert.throws(() => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }), undefined, tamper);
    assert.equal(existsSync(f.worktree), true, tamper);
    assert.equal(spawnSync('git', ['show-ref', '--verify', '--quiet', `refs/hotsheet/integration-source/${f.source}`],
      { cwd: f.project, env: withoutGitRepositoryEnv(process.env) }).status, 1);
  }
});

test('HS2-EVHMV3 verifies a reviewed findings-only worktree without inventing a code gate', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ findings: true });
  unlinkSync(f.gate);
  assert.equal(cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }).state, 'verified');
  assert.equal(existsSync(f.worktree), true);
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
});

test('HS2-EVHMV3 rejects incomplete findings evidence and active worktrees', ROOT_TEST_OPTIONS, () => {
  for (const tamper of ['claim', 'phase', 'notes', 'attachment', 'head', 'ci', 'handles', 'dirty']) {
    const f = fixture({ findings: true });
    unlinkSync(f.gate);
    if (tamper === 'claim') f.claim(true);
    if (tamper === 'phase') f.phase('verifying');
    if (tamper === 'notes') f.notes([]);
    if (tamper === 'attachment') f.notes([`<!-- hotsheet:note:begin findings-note created_at: 2026-11-09T00:00:00Z -->\n## Findings handoff\nbase ${f.source}\n<!-- hotsheet:note:end -->`]);
    if (tamper === 'head') git(f.worktree, 'commit', '--allow-empty', '-m', 'Unrelated head');
    if (tamper === 'ci') f.ci('failure');
    if (tamper === 'handles') f.handles(true);
    if (tamper === 'dirty') writeFileSync(join(f.worktree, 'untracked.txt'), 'synthetic\n');
    assert.throws(() => cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }), undefined, tamper);
    assert.equal(existsSync(f.worktree), true, tamper);
  }
});

test('HS2-EVHMV3 accepts an attributed red batch only after covering descendant CI', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  f.batchEntry.state = 'red';
  f.batchEntry.attributed = true;
  f.batchEntry.run = '12';
  f.batchEntry.concluded_at = Date.parse('2026-11-09T00:01:00Z') / 1000;
  f.batchEntry.failures = [{ key: '12:gate:failure', follow_up: 'HS2-FOLLOW',
    follow_up_ticket: { connection_id: connection, native_id: nextNative } }];
  git(f.project, 'commit', '--allow-empty', '-m', 'HS2-FOLLOW Correct batch gate');
  git(f.project, 'push', 'origin', 'main');
  f.ciHead(git(f.project, 'rev-parse', 'HEAD'));
  assert.equal(cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }).state, 'verified');
  // The correction may start before red-batch attribution while it is still running.
  f.batchEntry.concluded_at = Date.parse('2026-11-09T00:01:30Z') / 1000;
  f.ciHead(git(f.project, 'rev-parse', 'HEAD'), '2026-11-09T00:01:00Z', '2026-11-09T00:02:00Z');
  assert.equal(cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }).state, 'verified');
});

test('HS2-EVHMV3 rejects unrelated or failed red-batch correction evidence', ROOT_TEST_OPTIONS, () => {
  for (const tamper of ['unattributed', 'missing-followup', 'same-ci', 'same-head', 'old-ci', 'early-completed-ci',
    'noncovering-ci', 'failed-ci', 'wrong-tree', 'missing-archive', 'dirty']) {
    const f = fixture({ cherryPick: true, batch: true });
    recordReviewedHandoff(f, { proposal: false });
    unlinkSync(f.integratorGate);
    f.batchEntry.state = 'red';
    f.batchEntry.attributed = true;
    f.batchEntry.run = '12';
    f.batchEntry.concluded_at = Date.parse('2026-11-09T00:01:00Z') / 1000;
    f.batchEntry.failures = [{ key: '12:gate:failure', follow_up: 'HS2-FOLLOW',
      follow_up_ticket: { connection_id: connection, native_id: nextNative } }];
    git(f.project, 'commit', '--allow-empty', '-m', 'HS2-FOLLOW Correct batch gate');
    git(f.project, 'push', 'origin', 'main');
    f.ciHead(git(f.project, 'rev-parse', 'HEAD'));
    if (tamper === 'unattributed') f.batchEntry.attributed = false;
    if (tamper === 'missing-followup') f.batchEntry.failures = [];
    if (tamper === 'same-ci') {
      f.batchEntry.run = '1';
      f.batchEntry.failures[0].key = '1:gate:failure';
    }
    if (tamper === 'same-head') f.ciHead(f.shipping);
    if (tamper === 'old-ci') f.ciHead(git(f.project, 'rev-parse', 'HEAD'), '2026-11-09T00:00:00Z');
    if (tamper === 'early-completed-ci') f.ciHead(git(f.project, 'rev-parse', 'HEAD'),
      '2026-11-09T00:00:00Z', '2026-11-09T00:00:30Z');
    if (tamper === 'noncovering-ci') f.ciHead(git(f.project, 'rev-parse', `${f.shipping}^`));
    if (tamper === 'failed-ci') f.ci('failure');
    if (tamper === 'wrong-tree') f.smokeReceipt.tree = '0'.repeat(40);
    if (tamper === 'missing-archive') git(f.project, 'update-ref', '-d', `refs/hotsheet/integration-source/${f.source}`);
    if (tamper === 'dirty') writeFileSync(join(f.worktree, 'untracked.txt'), 'synthetic\n');
    if (tamper === 'wrong-tree') writeFileSync(f.receiptPath, JSON.stringify(f.smokeReceipt));
    assert.throws(() => cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }), undefined, tamper);
    assert.equal(existsSync(f.worktree), true, tamper);
  }
});

test('HS2-EVHMV3 verifies reviewed retired code with a unique shipped replacement', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true, superseded: true, retiredCode: true });
  recordSupersededReplay(f);
  unlinkSync(f.integratorGate);
  assert.equal(cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }).state, 'verified');
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
  assert.equal(git(f.project, 'rev-parse', `refs/hotsheet/integration-source/${f.source}`), f.source);
});

test('HS2-EVHMV3 allows a reviewed retired sibling when both have one shipped replacement', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true, superseded: true,
    retiredCode: true, retiredCodeSibling: true });
  recordSupersededReplay(f);
  unlinkSync(f.integratorGate);
  assert.equal(cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }).state, 'verified');
});

test('HS2-EVHMV3 refuses retired code without exact review, replacement, or archive proof', ROOT_TEST_OPTIONS, () => {
  for (const tamper of ['review', 'ambiguous', 'commit', 'batch', 'archive', 'claim', 'handles', 'dirty']) {
    const f = fixture({ cherryPick: true, batch: true, superseded: true, retiredCode: true });
    recordSupersededReplay(f);
    unlinkSync(f.integratorGate);
    if (tamper === 'review') f.notes([]);
    if (tamper === 'ambiguous') f.extraReplacement(true);
    if (tamper === 'commit') f.handoff('0'.repeat(40));
    if (tamper === 'batch') f.batchEntry.state = 'red';
    if (tamper === 'archive') git(f.project, 'update-ref', '-d', `refs/hotsheet/integration-source/${f.replacement}`);
    if (tamper === 'claim') f.claim(true);
    if (tamper === 'handles') f.handles(true);
    if (tamper === 'dirty') writeFileSync(join(f.worktree, 'untracked.txt'), 'synthetic\n');
    assert.throws(() => cleanup({ ...f.options, operation: 'operation', dryRun: true }, { run: f.run }), undefined, tamper);
    assert.equal(existsSync(f.worktree), true, tamper);
  }
});

test('HS2-X4MM1P cleans a retired findings handoff only through its unique shipped replacement', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true, retiredFindings: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
});

test('HS2-X4MM1P refuses active, ambiguous, unmatched, or unshipped retired findings', ROOT_TEST_OPTIONS, () => {
  for (const tamper of ['active', 'ambiguous', 'review', 'replacement', 'recovery', 'batch', 'receipt']) {
    const f = fixture({ cherryPick: true, batch: true, retiredFindings: true });
    recordReviewedHandoff(f, { proposal: false });
    unlinkSync(f.integratorGate);
    if (tamper === 'active') f.retiredPhase('blocked');
    if (tamper === 'ambiguous') f.extraReplacement(true);
    if (tamper === 'review') f.notes([]);
    if (tamper === 'replacement') f.phase('ci');
    if (tamper === 'recovery') f.retiredRecovery('wrong-note');
    if (tamper === 'batch') f.batchEntry.state = 'red';
    if (tamper === 'receipt') unlinkSync(f.receiptPath);
    assert.throws(() => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }), undefined, tamper);
    assert.equal(existsSync(f.worktree), true, tamper);
  }
});

test('HS2-VKGV08 and HS2-54M43C accept mixed ledger spellings backed by exact cwd results', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  assert.equal(existsSync(join(f.project, 'unrelated-local-edit.txt')), true);
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
  assert.equal(existsSync(f.worktree), false);
  assert.equal(existsSync(join(f.project, 'unrelated-local-edit.txt')), true);
});

test('HS2-8W51AA accepts an aborted attempt followed by one exact green shipped batch', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  f.addBatch('aborted-attempt', { ...structuredClone(f.batchEntry), state: 'aborted', main_commit: null });
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
  assert.equal(existsSync(f.worktree), false);
});

test('HS2-8W51AA still refuses ambiguous and non-green effective batch histories', ROOT_TEST_OPTIONS, () => {
  for (const history of ['two-green', 'only-aborted', 'aborted-then-red']) {
    const f = fixture({ cherryPick: true, batch: true });
    recordReviewedHandoff(f, { proposal: false });
    unlinkSync(f.integratorGate);
    if (history === 'two-green') f.addBatch('second-green', structuredClone(f.batchEntry));
    else {
      f.addBatch('aborted-attempt', { ...structuredClone(f.batchEntry), state: 'aborted' });
      f.batchEntry.state = history === 'only-aborted' ? 'aborted' : 'red';
    }
    assert.throws(() => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }),
      /multiple batches|not green/, history);
    assert.equal(existsSync(f.worktree), true, history);
  }
});

test('HS2-AYPN79 cleans a completed handoff after its worker refills on another ticket', ROOT_TEST_OPTIONS, () => {
  const f = fixture({ cherryPick: true, batch: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  f.refilled(true);
  assert.equal(cleanup({ ...f.options, operation: 'operation' }, { run: f.run }).state, 'removed');
  assert.equal(existsSync(f.worktree), false);
});

test('HS2-VKGV08 refuses dispatcher batches with mismatched coordinator or ledger source commits', ROOT_TEST_OPTIONS, () => {
  for (const tamper of ['coordinator', 'ledger']) {
    const f = fixture({ cherryPick: true, batch: true });
    recordReviewedHandoff(f, { proposal: false });
    unlinkSync(f.integratorGate);
    if (tamper === 'coordinator') f.handoff('0'.repeat(40));
    else f.batchEntry.tickets[0].source_commit = '0'.repeat(40);
    assert.throws(
      () => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }),
      /exact source commit mapping/,
      tamper,
    );
    assert.equal(existsSync(f.worktree), true, tamper);
  }
});

test('HS2-VKGV08 and HS2-54M43C reject red, mismatched, and unsuccessful batch evidence', ROOT_TEST_OPTIONS, () => {
  for (const tamper of [
    'red',
    'wrong-commit',
    'wrong-shipping',
    'wrong-tree',
    'wrong-checks',
    'wrong-cwd',
    'wrong-order',
    'wrong-ledger-order',
    'wrong-result',
    'failed-check',
    'missing-receipt',
  ]) {
    const f = fixture({ cherryPick: true, batch: true });
    recordReviewedHandoff(f);
    unlinkSync(f.integratorGate);
    if (tamper === 'red') f.batchEntry.state = 'red';
    if (tamper === 'wrong-commit') f.batchEntry.main_commit = git(f.project, 'rev-parse', `${f.shipping}^`);
    if (tamper === 'wrong-shipping') f.batchEntry.tickets[0].shipping_commits = ['0'.repeat(40)];
    if (tamper === 'wrong-tree') f.smokeReceipt.tree = '0'.repeat(40);
    if (tamper === 'wrong-checks') f.smokeReceipt.selected = ['cargo check'];
    if (tamper === 'wrong-cwd') f.smokeReceipt.results[1].cwd = 'migrator';
    if (tamper === 'wrong-order') f.smokeReceipt.selected.reverse();
    if (tamper === 'wrong-ledger-order') f.batchEntry.smoke_checks.reverse();
    if (tamper === 'wrong-result') f.smokeReceipt.results[1].command = 'npm run wrong';
    if (tamper === 'failed-check') f.smokeReceipt.results[0].status = 1;
    if (tamper === 'missing-receipt') unlinkSync(f.receiptPath);
    else writeFileSync(f.receiptPath, JSON.stringify(f.smokeReceipt));
    assert.throws(
      () => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }),
      /batch|smoke receipt/i,
      tamper,
    );
    assert.equal(existsSync(f.worktree), true, tamper);
  }
});

const hasBranch = (f) =>
  command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status === 0;

test('HS2-HR3ZX4 HS2-EBART6 reports a partial cleanup, then resumes only the branch deletion', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  f.interrupt();
  const partial = cleanup(f.options, { run: f.run });
  assert.equal(partial.state, 'partial');
  assert.deepEqual(partial.mutations, { worktree: 'removed', branch: 'preserved' });
  assert.match(partial.branchReason, /synthetic interruption/);
  assert.equal(partial.branch, f.branch);
  assert.equal(existsSync(f.worktree), false);
  assert.equal(command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status, 0);
  const canonical = join(realpathSync(join(f.project, '.claude', 'worktrees')), f.branch);
  const intent = join(
    f.common,
    'hotsheet-worktree-cleanup',
    `${createHash('sha256').update(`${slug}\n${canonical}`).digest('hex')}.json`,
  );
  assert.equal(JSON.parse(readFileSync(intent, 'utf8')).branch, f.branch);
  const dry = cleanup({ ...f.options, dryRun: true }, { run: f.run });
  assert.equal(dry.state, 'verified_already_removed');
  assert.deepEqual(dry.mutations, { worktree: 'already_removed', branch: 'verified' });
  assert.equal(command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status, 0);
  const resumed = cleanup(f.options, { run: f.run });
  assert.equal(resumed.state, 'already_removed');
  assert.deepEqual(resumed.mutations, { worktree: 'already_removed', branch: 'removed' });
  assert.equal(command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status, 1);
  const repeated = cleanup(f.options, { run: f.run });
  assert.equal(repeated.state, 'already_removed');
  assert.deepEqual(repeated.mutations, { worktree: 'already_removed', branch: 'absent' });
});

test('HS2-HR3ZX4 refuses an interrupted retry when its branch moved', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  f.interrupt();
  assert.equal(cleanup(f.options, { run: f.run }).state, 'partial');
  const base = git(f.project, 'rev-parse', `${f.source}^`);
  git(f.project, 'update-ref', `refs/heads/${f.branch}`, base);
  assert.throws(() => cleanup(f.options, { run: f.run }), /branch moved/);
  assert.equal(command('git', ['show-ref', '--verify', '--quiet', `refs/heads/${f.branch}`], f.project).status, 0);
});

// Rewind the primary checkout's local main (and its tracking ref) to the synthetic base
// while the bare remote keeps the green pushed main that contains the ticket commit.
function lagLocalMain(f) {
  const base = git(f.project, 'rev-parse', `${f.source}^`);
  git(f.project, 'reset', '--hard', base);
  git(f.project, 'update-ref', 'refs/remotes/origin/main', base);
  assert.notEqual(git(f.project, 'rev-parse', 'HEAD'), f.shipping);
  return base;
}

test('HS2-EBART6 removes the branch by confirmed origin/main ancestry while local main lags', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  lagLocalMain(f);
  // `git branch -d` would refuse here: the tip is not merged into the lagging local HEAD.
  assert.notEqual(command('git', ['merge-base', '--is-ancestor', f.source, 'HEAD'], f.project).status, 0);
  const result = cleanup(f.options, { run: f.run });
  assert.equal(result.state, 'removed');
  assert.deepEqual(result.mutations, { worktree: 'removed', branch: 'removed' });
  assert.equal(existsSync(f.worktree), false);
  assert.equal(hasBranch(f), false);
});

test('HS2-EBART6 finishes an interrupted cleanup while local main lags origin/main', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  lagLocalMain(f);
  f.interrupt();
  assert.equal(cleanup(f.options, { run: f.run }).state, 'partial');
  assert.equal(hasBranch(f), true);
  const resumed = cleanup(f.options, { run: f.run });
  assert.deepEqual(resumed.mutations, { worktree: 'already_removed', branch: 'removed' });
  assert.equal(hasBranch(f), false);
});

function divergeRemote(f) {
  const base = git(f.project, 'rev-parse', `${f.source}^`);
  const diverged = git(f.project, 'commit-tree', `${base}^{tree}`, '-p', base, '-m', 'Synthetic divergent main');
  git(f.project, 'push', '--force', 'origin', `${diverged}:refs/heads/main`);
  return diverged;
}

test('HS2-EBART6 preserves the worktree and branch when origin/main is missing, stale, or diverged', ROOT_TEST_OPTIONS, () => {
  for (const condition of ['missing', 'stale', 'diverged']) {
    const f = fixture();
    f.phase(null);
    lagLocalMain(f);
    const remote = join(f.root, 'remote.git');
    if (condition === 'missing') git(remote, 'update-ref', '-d', 'refs/heads/main');
    if (condition === 'diverged') divergeRemote(f);
    if (condition === 'stale') {
      // Another clone advances origin/main to a commit this checkout has never fetched.
      const other = join(f.root, 'other');
      git(f.root, 'clone', '-q', '-b', 'main', remote, other);
      git(other, 'config', 'user.name', 'Synthetic Test');
      git(other, 'config', 'user.email', 'synthetic@example.invalid');
      git(other, 'commit', '--allow-empty', '-m', 'Synthetic unfetched main');
      git(other, 'push', 'origin', 'main');
    }
    assert.throws(
      () => cleanup(f.options, { run: f.run }),
      condition === 'stale' ? /not available locally/ : condition === 'diverged' ? /not on origin\/main/ : /refs\/heads\/main|ls-remote|failed/,
      condition,
    );
    assert.equal(existsSync(f.worktree), true, condition);
    assert.equal(hasBranch(f), true, condition);
  }
});

test('HS2-EBART6 keeps the branch when origin/main diverges after a partial cleanup', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  f.interrupt();
  assert.equal(cleanup(f.options, { run: f.run }).state, 'partial');
  divergeRemote(f);
  assert.throws(() => cleanup(f.options, { run: f.run }), /not on origin\/main/);
  assert.equal(hasBranch(f), true);
});

// HS2-9KY275: CI First ships without an exact-tree receipt and restacks change the tree.
const ciFirst = { preset: 'ci-first', source: 'project', push_without_receipt: true };
function ciFirstFixture(options = {}) {
  const f = fixture({ restack: true, ...options });
  f.phase(null);
  unlinkSync(f.gate);
  f.strategy(ciFirst);
  assert.notEqual(f.shipping, f.source);
  assert.notEqual(command('git', ['merge-base', '--is-ancestor', f.source, f.shipping], f.project).status, 0);
  return f;
}

test('HS2-9KY275 removes a restacked CI First worktree by shipped patch and green covering CI', ROOT_TEST_OPTIONS, () => {
  const f = ciFirstFixture();
  const dry = cleanup({ ...f.options, dryRun: true }, { run: f.run });
  assert.equal(dry.state, 'verified');
  assert.equal(dry.proof, 'ci-first-patch');
  assert.equal(existsSync(f.worktree), true);
  assert.deepEqual(f.strategyCalls.at(-1), ['coordination', '--project', realpathSync(f.project), 'development-strategy-resolve']);
  const result = cleanup(f.options, { run: f.run });
  assert.equal(result.state, 'removed');
  assert.deepEqual(result.mutations, { worktree: 'removed', branch: 'removed' });
  assert.equal(existsSync(f.worktree), false);
  assert.equal(hasBranch(f), false);
  assert.equal(cleanup(f.options, { run: f.run }).state, 'already_removed');
});

// HS2-EA6DWX: Git's default patch-id strips whitespace, so a restack that shipped a different
// string literal, indentation or tab counted as the source patch and the branch was deleted.
test('HS2-EA6DWX refuses CI First cleanup when the shipped patch differs only in whitespace', ROOT_TEST_OPTIONS, () => {
  for (const [name, sourceContent, shippedContent] of [
    ['string literal', 'sep = ", "\n', 'sep = ","\n'],
    ['indent', 'steps:\n  - run: build\n', 'steps:\n    - run: build\n'],
    ['tab', 'all:\n\tmake build\n', 'all:\n    make build\n'],
  ]) {
    const f = ciFirstFixture({ sourceContent, shippedContent });
    assert.throws(() => cleanup(f.options, { run: f.run }), /patch is not on origin\/main/, name);
    assert.equal(existsSync(f.worktree), true, name);
    assert.equal(hasBranch(f), true, name);
  }
});

test('HS2-EA6DWX refuses CI First cleanup when Git cannot compute a verbatim patch id', ROOT_TEST_OPTIONS, () => {
  const f = ciFirstFixture();
  const run = (binary, args, cwd, input) =>
    binary === 'git' && args[0] === 'patch-id'
      ? { status: 129, stdout: '', stderr: "error: unknown option `verbatim'" }
      : f.run(binary, args, cwd, input);
  assert.throws(() => cleanup(f.options, { run }), /patch is not on origin\/main/);
  assert.equal(existsSync(f.worktree), true);
  assert.equal(hasBranch(f), true);
});

test('HS2-EA6DWX still removes a CI First worktree whose restack shipped the identical patch', ROOT_TEST_OPTIONS, () => {
  const content = 'sep = ", "\n\tindented\n';
  const f = ciFirstFixture({ sourceContent: content, shippedContent: content });
  assert.equal(cleanup({ ...f.options, dryRun: true }, { run: f.run }).proof, 'ci-first-patch');
  const result = cleanup(f.options, { run: f.run });
  assert.equal(result.state, 'removed');
  assert.equal(hasBranch(f), false);
});

test('HS2-9KY275 accepts an unrestacked CI First fast-forward without a receipt', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  f.phase(null);
  unlinkSync(f.gate);
  f.strategy(ciFirst);
  assert.equal(cleanup(f.options, { run: f.run }).state, 'removed');
  assert.equal(hasBranch(f), false);
});

test('HS2-9KY275 passes the ticket strategy override to the resolver', ROOT_TEST_OPTIONS, () => {
  const f = ciFirstFixture();
  f.tags(['tier:T1', 'development-strategy:ticket-assured']);
  f.strategy({ preset: 'ticket-assured', source: 'ticket', push_without_receipt: false });
  assert.throws(() => cleanup(f.options, { run: f.run }),
    /local gate in this worktree; CI First proof unavailable: resolved strategy is ticket-assured/);
  assert.deepEqual(f.strategyCalls.at(-1).slice(-2), ['--ticket', 'ticket-assured']);
  f.tags(['development-strategy:ci-first', 'development-strategy:ticket-assured']);
  assert.throws(() => cleanup(f.options, { run: f.run }), /conflicting development strategy tags/);
  assert.equal(existsSync(f.worktree), true);
  assert.equal(hasBranch(f), true);
});

test('HS2-9KY275 refuses CI First cleanup while covering CI is red or pending', ROOT_TEST_OPTIONS, () => {
  for (const condition of ['failure', 'cancelled', 'in_progress', 'queued']) {
    const f = ciFirstFixture();
    if (condition === 'in_progress' || condition === 'queued') f.ciStatus(condition);
    else f.ci(condition);
    assert.throws(() => cleanup(f.options, { run: f.run }), /covering main CI is/, condition);
    assert.equal(existsSync(f.worktree), true, condition);
    assert.equal(hasBranch(f), true, condition);
  }
});

test('HS2-9KY275 refuses CI First cleanup with unique local commits or dirty files', ROOT_TEST_OPTIONS, () => {
  for (const condition of ['unique-commit', 'unique-earlier-commit', 'merge', 'tracked-edit', 'untracked',
    'other-shipping']) {
    const f = ciFirstFixture();
    if (condition === 'unique-commit') {
      writeFileSync(join(f.worktree, 'later.txt'), 'not shipped\n');
      git(f.worktree, 'add', 'later.txt');
      git(f.worktree, 'commit', '-m', `${slug} Add unshipped change`);
    }
    if (condition === 'unique-earlier-commit') {
      // An unshipped commit below a shipped HEAD patch must still be refused.
      git(f.worktree, 'reset', '--hard', `${f.source}^`);
      writeFileSync(join(f.worktree, 'earlier.txt'), 'not shipped\n');
      git(f.worktree, 'add', 'earlier.txt');
      git(f.worktree, 'commit', '-m', `${slug} Add unshipped earlier change`);
      git(f.worktree, 'cherry-pick', f.source);
    }
    if (condition === 'merge') git(f.worktree, 'merge', '--no-ff', '-m', `${slug} Merge synthetic main`, f.unrelated);
    if (condition === 'tracked-edit') writeFileSync(join(f.worktree, 'ticket.txt'), 'uncommitted\n');
    if (condition === 'untracked') writeFileSync(join(f.worktree, 'untracked.txt'), 'preserve\n');
    if (condition === 'other-shipping') {
      // The named shipping commit must be the ticket's change, not any green main commit.
      f.options.shipping = f.unrelated;
      f.ciHead(f.unrelated);
    }
    const head = git(f.worktree, 'rev-parse', 'HEAD');
    const reason = condition === 'other-shipping' ? /not the shipped commit or its exact patch/
      : ['tracked-edit', 'untracked'].includes(condition) ? /tracked or non-ignored untracked edits/
        : /source branch has commits whose patch is not on origin\/main/;
    for (const dryRun of [true, false])
      assert.throws(() => cleanup({ ...f.options, dryRun }, { run: f.run }), reason, condition);
    assert.equal(existsSync(f.worktree), true, condition);
    assert.equal(git(f.project, 'rev-parse', f.branch), head, condition);
  }
});

test('HS2-9KY275 keeps the receipt requirement for other strategies or an unresolved strategy', ROOT_TEST_OPTIONS, () => {
  for (const value of [
    { preset: 'risk-guided', source: 'project', push_without_receipt: false },
    { preset: 'ticket-assured', source: 'project', push_without_receipt: false },
    { preset: 'ci-first', source: 'project', push_without_receipt: false },
    null,
  ]) {
    const f = ciFirstFixture();
    f.strategy(value);
    assert.throws(
      () => cleanup(f.options, { run: f.run }),
      /no successful exact-tree local gate in this worktree; CI First proof unavailable/,
      value?.preset ?? 'unresolved',
    );
    assert.equal(existsSync(f.worktree), true);
    assert.equal(hasBranch(f), true);
  }
});

test('HS2-9KY275 resumes an interrupted CI First cleanup by re-proving the shipped patch', ROOT_TEST_OPTIONS, () => {
  const f = ciFirstFixture();
  f.interrupt();
  const partial = cleanup(f.options, { run: f.run });
  assert.equal(partial.state, 'partial');
  assert.equal(existsSync(f.worktree), false);
  assert.equal(hasBranch(f), true);
  const dry = cleanup({ ...f.options, dryRun: true }, { run: f.run });
  assert.deepEqual(dry.mutations, { worktree: 'already_removed', branch: 'verified' });
  const resumed = cleanup(f.options, { run: f.run });
  assert.deepEqual(resumed.mutations, { worktree: 'already_removed', branch: 'removed' });
  assert.equal(hasBranch(f), false);
});

test('HS2-9KY275 keeps an interrupted CI First branch whose patch left origin/main', ROOT_TEST_OPTIONS, () => {
  const f = ciFirstFixture();
  f.interrupt();
  assert.equal(cleanup(f.options, { run: f.run }).state, 'partial');
  git(f.project, 'push', '--force', 'origin', `${f.unrelated}:refs/heads/main`);
  assert.throws(() => cleanup(f.options, { run: f.run }), /not on origin\/main|not preserved/);
  assert.equal(hasBranch(f), true);
});

// HS2-77QE0T: a reviewed nonbatch handoff integrated under CI First has no integrator receipt.
function ciFirstHandoffFixture() {
  const f = fixture({ restack: true });
  unlinkSync(f.gate);
  unlinkSync(f.integratorGate);
  recordReviewedHandoff(f);
  f.strategy(ciFirst);
  f.options.operation = 'operation';
  return f;
}

test('HS2-77QE0T removes a restacked CI First reviewed handoff by shipped patch and green CI', ROOT_TEST_OPTIONS, () => {
  const f = ciFirstHandoffFixture();
  const dry = cleanup({ ...f.options, dryRun: true }, { run: f.run });
  assert.equal(dry.state, 'verified');
  assert.equal(dry.proof, 'ci-first-patch');
  const result = cleanup(f.options, { run: f.run });
  assert.equal(result.state, 'removed');
  assert.deepEqual(result.mutations, { worktree: 'removed', branch: 'removed' });
  assert.equal(existsSync(f.worktree), false);
  assert.equal(hasBranch(f), false);
  assert.equal(git(f.project, 'rev-parse', `refs/hotsheet/integration-source/${f.source}`), f.source);
});

test('HS2-77QE0T refuses a CI First handoff with red or pending CI, unshipped commits, or dirty files', ROOT_TEST_OPTIONS, () => {
  for (const condition of ['failure', 'in_progress', 'unique-commit', 'tracked-edit', 'untracked', 'claim',
    'missing-record', 'missing-archive', 'other-shipping']) {
    const f = ciFirstHandoffFixture();
    if (condition === 'failure') f.ci('failure');
    if (condition === 'in_progress') f.ciStatus('in_progress');
    if (condition === 'unique-commit') {
      writeFileSync(join(f.worktree, 'later.txt'), 'not shipped\n');
      git(f.worktree, 'add', 'later.txt');
      git(f.worktree, 'commit', '-m', `${slug} Add unshipped change`);
    }
    if (condition === 'tracked-edit') writeFileSync(join(f.worktree, 'ticket.txt'), 'uncommitted\n');
    if (condition === 'untracked') writeFileSync(join(f.worktree, 'untracked.txt'), 'preserve\n');
    if (condition === 'claim') f.claim(true);
    if (condition === 'missing-record')
      rmSync(join(f.common, 'hotsheet-integrations'), { recursive: true, force: true });
    if (condition === 'missing-archive') git(f.project, 'update-ref', '-d', `refs/hotsheet/integration-source/${f.source}`);
    if (condition === 'other-shipping') {
      f.options.shipping = f.unrelated;
      f.ciHead(f.unrelated);
    }
    const reason = {
      failure: /covering main CI is failure/,
      in_progress: /covering main CI is pending/,
      'unique-commit': /source branch has commits whose patch is not on origin\/main/,
      'tracked-edit': /tracked or non-ignored untracked edits/,
      untracked: /tracked or non-ignored untracked edits/,
      claim: /active claim/,
      'missing-record': /integration record is missing/,
      'missing-archive': /archive ref|Needed a single revision/,
      'other-shipping': /not the shipped commit or its exact patch/,
    }[condition];
    const head = git(f.worktree, 'rev-parse', 'HEAD');
    for (const dryRun of [true, false])
      assert.throws(() => cleanup({ ...f.options, dryRun }, { run: f.run }), reason, condition);
    assert.equal(existsSync(f.worktree), true, condition);
    assert.equal(git(f.project, 'rev-parse', f.branch), head, condition);
  }
});

test('HS2-77QE0T keeps the integrator receipt for other strategies and batch handoffs', ROOT_TEST_OPTIONS, () => {
  for (const value of [{ preset: 'risk-guided', source: 'project', push_without_receipt: false }, null]) {
    const f = ciFirstHandoffFixture();
    f.strategy(value);
    assert.throws(() => cleanup(f.options, { run: f.run }),
      /no successful exact-tree local gate in the integrator; CI First proof unavailable/, value?.preset ?? 'unresolved');
    assert.equal(existsSync(f.worktree), true);
    assert.equal(hasBranch(f), true);
  }
  // A batch handoff's smoke receipt is its own gate; CI First does not replace it.
  const f = fixture({ cherryPick: true, batch: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  unlinkSync(f.receiptPath);
  f.strategy(ciFirst);
  assert.throws(() => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }), /smoke receipt/);
  assert.equal(f.strategyCalls.length, 0);
  assert.equal(existsSync(f.worktree), true);
});

// HS2-KVDCP3: a dispatcher code handoff integrated serially under CI First has neither a
// legacy CI proposal nor a batch ledger member.
function serialDispatcherFixture() {
  const f = fixture({ restack: true });
  unlinkSync(f.gate);
  unlinkSync(f.integratorGate);
  recordReviewedHandoff(f, { proposal: false });
  f.strategy(ciFirst);
  f.options.operation = 'operation';
  return f;
}

test('HS2-KVDCP3 removes a serial CI First dispatcher handoff mapped by its handoff and integration record', ROOT_TEST_OPTIONS, () => {
  const f = serialDispatcherFixture();
  const dry = cleanup({ ...f.options, dryRun: true }, { run: f.run });
  assert.equal(dry.state, 'verified');
  assert.equal(dry.proof, 'ci-first-patch');
  const result = cleanup(f.options, { run: f.run });
  assert.equal(result.state, 'removed');
  assert.deepEqual(result.mutations, { worktree: 'removed', branch: 'removed' });
  assert.equal(existsSync(f.worktree), false);
  assert.equal(hasBranch(f), false);
  assert.equal(git(f.project, 'rev-parse', `refs/hotsheet/integration-source/${f.source}`), f.source);
});

test('HS2-KVDCP3 refuses a serial dispatcher handoff without every independent mapping', ROOT_TEST_OPTIONS, () => {
  for (const condition of ['handoff-commit', 'record-source', 'record-shipping', 'missing-record',
    'missing-archive', 'not-ci-first', 'red-ci', 'unique-commit']) {
    const f = serialDispatcherFixture();
    const recordFile = () => {
      const qualified = `@${projectId}/${connection}:${native}`;
      return join(f.common, 'hotsheet-integrations', createHash('sha256').update(qualified).digest('hex'),
        'operation.json');
    };
    const editRecord = (change) => {
      const record = JSON.parse(readFileSync(recordFile(), 'utf8'));
      change(record);
      writeFileSync(recordFile(), JSON.stringify(record));
    };
    if (condition === 'handoff-commit') f.handoff('0'.repeat(40));
    if (condition === 'record-source') editRecord((record) => { record.source_commits = ['0'.repeat(40)]; });
    if (condition === 'record-shipping') editRecord((record) => { record.shipping_commits = ['0'.repeat(40)]; });
    if (condition === 'missing-record')
      rmSync(join(f.common, 'hotsheet-integrations'), { recursive: true, force: true });
    if (condition === 'missing-archive') git(f.project, 'update-ref', '-d', `refs/hotsheet/integration-source/${f.source}`);
    if (condition === 'not-ci-first') f.strategy({ preset: 'risk-guided', source: 'project', push_without_receipt: false });
    if (condition === 'red-ci') f.ci('failure');
    if (condition === 'unique-commit') {
      writeFileSync(join(f.worktree, 'later.txt'), 'not shipped\n');
      git(f.worktree, 'add', 'later.txt');
      git(f.worktree, 'commit', '-m', `${slug} Add unshipped change`);
    }
    const reason = {
      'handoff-commit': /exact source commit mapping/,
      'record-source': /integration record does not map/,
      'record-shipping': /integration record does not map/,
      'missing-record': /integration record is missing/,
      'missing-archive': /archive ref|Needed a single revision/,
      'not-ci-first': /no successful exact-tree local gate in the integrator; CI First proof unavailable/,
      'red-ci': /covering main CI is failure/,
      'unique-commit': /source branch has commits whose patch is not on origin\/main/,
    }[condition];
    const head = git(f.worktree, 'rev-parse', 'HEAD');
    for (const dryRun of [true, false])
      assert.throws(() => cleanup({ ...f.options, dryRun }, { run: f.run }), reason, condition);
    assert.equal(existsSync(f.worktree), true, condition);
    assert.equal(git(f.project, 'rev-parse', f.branch), head, condition);
  }
});

test('HS2-KVDCP3 keeps the batch member mapping when the handoff belongs to a batch', ROOT_TEST_OPTIONS, () => {
  // A ledger member that names another source commit is never bypassed by the serial rule.
  const f = fixture({ cherryPick: true, batch: true });
  recordReviewedHandoff(f, { proposal: false });
  unlinkSync(f.integratorGate);
  f.batchEntry.tickets[0].source_commit = '0'.repeat(40);
  f.strategy(ciFirst);
  assert.throws(() => cleanup({ ...f.options, operation: 'operation' }, { run: f.run }),
    /exact source commit mapping/);
  assert.equal(existsSync(f.worktree), true);
});
