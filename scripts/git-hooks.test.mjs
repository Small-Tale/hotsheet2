import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const source = resolve(dirname(fileURLToPath(import.meta.url)), '..');
/**
 * HS2-3NXPGC: every Git process a fixture starts reads the repository's isolated test config
 * (`.cargo/test-gitconfig`, HS2-M269HC), never the developer's. Ambient settings started a detached
 * `git maintenance run --auto` that kept writing into the fixture while `dispose()` removed it,
 * failing cleanup with ENOTEMPTY.
 */
const testGitEnv = () => ({
  ...withoutGitRepositoryEnv(process.env),
  GIT_CONFIG_GLOBAL: resolve(source, '.cargo/test-gitconfig'),
  GIT_CONFIG_NOSYSTEM: '1',
});
const run = (program, args, cwd, env = testGitEnv()) =>
  execFileSync(program, args, { cwd, env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
const put = (path, content) => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
};
const executable = (path, content) => {
  put(path, content);
  chmodSync(path, 0o755);
};

function fixture() {
  const root = mkdtempSync(resolve(tmpdir(), 'hs-git-hooks-'));
  const repo = resolve(root, 'repo');
  mkdirSync(repo);
  run('git', ['init', '-b', 'main'], repo);
  run('git', ['config', 'user.name', 'Hot Sheet Test'], repo);
  run('git', ['config', 'user.email', 'test@invalid.example'], repo);
  for (const path of ['clients/web', 'migrator', 'spikes/kerf-webawesome'])
    mkdirSync(resolve(repo, path), { recursive: true });
  for (const path of [
    'scripts/check.sh',
    'scripts/push.sh',
    'scripts/main-integration-window.mjs',
    'scripts/main-integration-options.mjs',
    'scripts/integration-record.mjs',
    'scripts/ci-gate.mjs',
    'clients/web/scripts/repository-env.mjs',
    '.githooks/pre-commit',
    '.githooks/pre-push',
    '.githooks/reference-transaction',
  ]) {
    const target = resolve(repo, path);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(resolve(source, path), target);
    chmodSync(target, 0o755);
  }
  put(resolve(repo, 'seed'), 'seed\n');
  run(
    'git',
    [
      'add',
      'seed',
      'scripts/check.sh',
      'scripts/push.sh',
      'scripts/main-integration-window.mjs',
      'scripts/main-integration-options.mjs',
      'scripts/integration-record.mjs',
      'scripts/ci-gate.mjs',
      'clients/web/scripts/repository-env.mjs',
      '.githooks/pre-commit',
      '.githooks/pre-push',
      '.githooks/reference-transaction',
    ],
    repo,
  );
  run('git', ['commit', '-m', 'Seed'], repo);
  return { root, repo, dispose: () => rmSync(root, { recursive: true, force: true }) };
}

test('HS2-3NXPGC fixture Git reads the isolated test config, so no detached maintenance outlives a case', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    assert.equal(run('git', ['config', '--get', 'maintenance.auto'], f.repo).trim(), 'false');
    assert.equal(run('git', ['config', '--get', 'gc.auto'], f.repo).trim(), '0');
    assert.equal(
      run('git', ['config', '--show-origin', '--get', 'user.email'], f.repo).trim().split('\t')[1],
      'test@invalid.example',
    );
  } finally {
    f.dispose();
  }
  assert.equal(existsSync(f.root), false);
});

test('HS2-RS0FFT required gate uses receipt validation without an environment bypass', ROOT_TEST_OPTIONS, () => {
  assert.match(readFileSync(resolve(source, 'scripts/check.sh'), 'utf8'), /local-gate\.mjs/);
  assert.doesNotMatch(readFileSync(resolve(source, '.githooks/pre-push'), 'utf8'), /HOTSHEET_GATE_PASSED_TREE/);
});

test('HS2-BND42N reserves main to push a gated tree and rejects direct main push', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const log = resolve(f.root, 'gate.log');
    const fail = resolve(f.root, 'fail');
    const bin = resolve(f.root, 'bin');
    executable(
      resolve(bin, 'zsh'),
      '#!/bin/sh\nif [ "$2" = "npm run format:check" ]; then exit 0; fi\nexec /bin/sh "$@"\n',
    );
    executable(
      resolve(f.repo, 'scripts/check.sh'),
      `#!/bin/sh\ntree=$(git rev-parse 'HEAD^{tree}')\nif [ "\${1:-}" = '--verify-receipt' ]; then test -f ".git/test-gate-$tree"; exit; fi\n[ -f ".git/test-gate-$tree" ] && exit 0\nprintf 'check\\n' >> "$HOTSHEET_HOOK_TEST_LOG"\n[ ! -f "$HOTSHEET_HOOK_TEST_FAIL" ] || exit 1\ntouch ".git/test-gate-$tree"\n`,
    );
    run('git', ['add', 'scripts/check.sh'], f.repo);
    run('git', ['commit', '-m', 'Fixture gate'], f.repo);
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
      HOTSHEET_HOOK_TEST_FAIL: fail,
      HOTSHEET_GATE_PASSED_TREE: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo).trim(),
    };
    // HS2-CV0JC8: the gate runs before the push, which only verifies its receipt.
    run('bash', ['scripts/check.sh'], f.repo, env);
    run('bash', ['scripts/push.sh'], f.repo, env);
    assert.equal(readFileSync(log, 'utf8'), 'check\n');
    const pushed = run('git', ['rev-parse', 'refs/heads/main'], remote).trim();
    put(resolve(f.repo, 'next'), 'next\n');
    run('git', ['add', 'next'], f.repo);
    run('git', ['commit', '-m', 'Next'], f.repo, env);
    put(fail, 'fail');
    assert.throws(() => run('bash', ['scripts/check.sh'], f.repo, env));
    assert.throws(() => run('bash', ['scripts/push.sh'], f.repo, env), /No exact-tree gate receipt/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], remote).trim(), pushed);
    assert.throws(() => run('git', ['show-ref', '--verify', 'refs/hotsheet/main-integration-window'], f.repo));
    rmSync(fail);
    assert.throws(() => run('git', ['push', 'origin', 'main'], f.repo, env));
    run('bash', ['scripts/check.sh'], f.repo, env);
    run('bash', ['scripts/push.sh'], f.repo, env);
    assert.equal(readFileSync(log, 'utf8'), 'check\ncheck\ncheck\n');
    assert.notEqual(run('git', ['rev-parse', 'refs/heads/main'], remote).trim(), pushed);
  } finally {
    f.dispose();
  }
});

test('HS2-CD3D2T pre-commit rejects staged whitespace before formatting', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const bin = resolve(f.root, 'bin');
    const log = resolve(f.root, 'format.log');
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nprintf "format\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\n');
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
    };
    put(resolve(f.repo, 'bad'), 'bad  \n');
    run('git', ['add', 'bad'], f.repo);
    assert.throws(() => run('git', ['commit', '-m', 'Bad'], f.repo, env));
    assert.equal(existsSync(log), false);
    put(resolve(f.repo, 'bad'), 'good\n');
    run('git', ['add', 'bad'], f.repo);
    run('git', ['commit', '-m', 'Good'], f.repo, env);
    assert.equal(readFileSync(log, 'utf8'), 'format\n');
  } finally {
    f.dispose();
  }
});

test('HS2-9EGWC4 pre-commit checks only whitespace for a registry-only commit', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const bin = resolve(f.root, 'bin');
    const log = resolve(f.root, 'format.log');
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nprintf "format\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\n');
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
    };
    // Unrelated staged work stays out of Hot Sheet's path-limited commit, which skips the format check.
    put(resolve(f.repo, 'code.ts'), 'staged\n');
    run('git', ['add', 'code.ts'], f.repo);
    put(resolve(f.repo, '.hotsheet2/groups/7K3M9P2QXA.json'), '{\n  "name": "Sprint"\n}\n');
    run('git', ['add', '.hotsheet2/groups/7K3M9P2QXA.json'], f.repo);
    run(
      'git',
      ['commit', '-q', '--only', '-m', 'Create group Sprint', '--', '.hotsheet2/groups/7K3M9P2QXA.json'],
      f.repo,
      env,
    );
    assert.equal(existsSync(log), false);
    assert.equal(run('git', ['diff', '--cached', '--name-only'], f.repo).trim(), 'code.ts');
    // Whitespace still fails a registry-only commit.
    put(resolve(f.repo, '.hotsheet2/groups/7K3M9P2QXB.json'), '{"name": "Bad"}  \n');
    run('git', ['add', '.hotsheet2/groups/7K3M9P2QXB.json'], f.repo);
    assert.throws(() =>
      run('git', ['commit', '-q', '--only', '-m', 'Bad', '--', '.hotsheet2/groups/7K3M9P2QXB.json'], f.repo, env),
    );
    // Any other path keeps the full gate, even beside registry files.
    put(resolve(f.repo, '.hotsheet2/groups/7K3M9P2QXB.json'), '{"name": "Good"}\n');
    run('git', ['add', '.hotsheet2/groups/7K3M9P2QXB.json'], f.repo);
    run('git', ['commit', '-q', '-m', 'Mixed'], f.repo, env);
    assert.equal(readFileSync(log, 'utf8'), 'format\n');
  } finally {
    f.dispose();
  }
});

test('HS2-9EGWC4 pre-push lets only a registry-only fast-forward skip the gate and window', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    // Without a reservation the main-window verification (run through zsh) refuses.
    const bin = resolve(f.root, 'bin');
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nexit 1\n');
    const log = resolve(f.root, 'gate.log');
    // Fixture commits bypass the hooks by pointing at an empty hooks directory.
    const noHooks = resolve(f.root, 'no-hooks');
    mkdirSync(noHooks);
    const commit = (args) => run('git', ['-c', `core.hooksPath=${noHooks}`, 'commit', '-q', ...args], f.repo);
    executable(
      resolve(f.repo, 'scripts/check.sh'),
      '#!/bin/sh\nprintf "check\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\nexit 1\n',
    );
    run('git', ['add', 'scripts/check.sh'], f.repo);
    run('git', ['commit', '-q', '-m', 'Failing fixture gate'], f.repo);
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '-q', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    run('git', ['push', '-q', 'origin', 'main', 'main:refs/heads/feature'], f.repo);
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
    };
    const remoteMain = () => run('git', ['rev-parse', 'refs/heads/main'], remote).trim();
    const entry = (id, name) => {
      put(resolve(f.repo, `.hotsheet2/groups/${id}.json`), `{\n  "name": "${name}"\n}\n`);
      run('git', ['add', `.hotsheet2/groups/${id}.json`], f.repo);
      commit(['-m', `Create group ${name}`]);
    };
    // Two registry commits go to main without a reservation and without the gate.
    entry('7K3M9P2QXA', 'Sprint');
    entry('7K3M9P2QXB', 'Backlog');
    run('git', ['push', '-q', 'origin', 'main'], f.repo, env);
    assert.equal(remoteMain(), run('git', ['rev-parse', 'HEAD'], f.repo).trim());
    // The same holds for another branch.
    run('git', ['checkout', '-q', '-b', 'feature', 'origin/feature'], f.repo);
    entry('7K3M9P2QXC', 'Feature');
    run('git', ['push', '-q', 'origin', 'feature'], f.repo, env);
    assert.equal(existsSync(log), false);
    run('git', ['checkout', '-q', 'main'], f.repo);
    // A code change in the range keeps the main reservation requirement.
    const published = remoteMain();
    put(resolve(f.repo, 'code.ts'), 'code\n');
    run('git', ['add', 'code.ts'], f.repo);
    commit(['-m', 'Code']);
    entry('7K3M9P2QXD', 'After code');
    assert.throws(() => run('git', ['push', '-q', 'origin', 'main'], f.repo, env));
    assert.equal(remoteMain(), published);
    // A new branch has no base to compare, so it takes the gate.
    run('git', ['checkout', '-q', '-b', 'fresh', published], f.repo);
    entry('7K3M9P2QXE', 'Fresh');
    assert.throws(() => run('git', ['push', '-q', 'origin', 'fresh'], f.repo, env));
    assert.equal(readFileSync(log, 'utf8'), 'check\n');
    // A forced rewrite is never a registry-only fast-forward.
    run('git', ['checkout', '-q', 'main'], f.repo);
    run('git', ['reset', '-q', '--hard', published], f.repo);
    run('git', ['reset', '-q', '--hard', 'HEAD~1'], f.repo);
    entry('7K3M9P2QXF', 'Rewritten');
    assert.throws(() => run('git', ['push', '-q', '--force', 'origin', 'main'], f.repo, env));
    assert.equal(remoteMain(), published);
  } finally {
    f.dispose();
  }
});

test('HS2-ENKHFH pre-push classifies large registry and mixed changes within its normal reservation path', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const bin = resolve(f.root, 'bin');
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nexit 42\n');
    const head = () => run('git', ['rev-parse', 'HEAD'], f.repo).trim();
    const base = head();
    const invokeHook = (next) =>
      execFileSync('bash', ['.githooks/pre-push', 'origin', 'synthetic-unused'], {
        cwd: f.repo,
        env: { ...testGitEnv(), PATH: `${bin}:${process.env.PATH}` },
        input: `refs/heads/main ${next} refs/heads/main ${base}\n`,
        stdio: ['pipe', 'pipe', 'pipe'],
        timeout: 8000,
      });

    run('git', ['commit', '-q', '--allow-empty', '-m', 'Empty change'], f.repo);
    assert.throws(() => invokeHook(head()), { status: 42 });

    for (let index = 0; index < 180; index += 1) {
      put(resolve(f.repo, `.hotsheet2/groups/${'G'.repeat(110)}-${index}.json`), '{}\n');
    }
    run('git', ['add', '--', '.hotsheet2'], f.repo);
    run('git', ['commit', '-q', '-m', 'Large registry change'], f.repo);
    const paths = run('git', ['log', '--format=', '--name-only', '--no-renames', `${base}..HEAD`], f.repo);
    assert.ok(Buffer.byteLength(paths) > 20_850, 'exercise a path list larger than the observed stall');
    invokeHook(head());

    put(resolve(f.repo, 'code.ts'), 'code\n');
    run('git', ['add', '--', 'code.ts'], f.repo);
    run('git', ['commit', '-q', '-m', 'Mix a code change into the same range'], f.repo);
    assert.throws(() => invokeHook(head()), { status: 42 });
  } finally {
    f.dispose();
  }
});

test('HS2-9PYNCN milestone registry entries take the registry fast paths like group entries', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const bin = resolve(f.root, 'bin');
    const log = resolve(f.root, 'gate.log');
    // The format check and the main-window verification both run through zsh: log and refuse.
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nprintf "zsh\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\nexit 1\n');
    const noHooks = resolve(f.root, 'no-hooks');
    mkdirSync(noHooks);
    executable(
      resolve(f.repo, 'scripts/check.sh'),
      '#!/bin/sh\nprintf "check\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\nexit 1\n',
    );
    run('git', ['add', 'scripts/check.sh'], f.repo);
    run('git', ['commit', '-q', '-m', 'Failing fixture gate'], f.repo);
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '-q', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    run('git', ['push', '-q', 'origin', 'main'], f.repo);
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
    };
    const remoteMain = () => run('git', ['rev-parse', 'refs/heads/main'], remote).trim();
    // A milestone-only commit passes pre-commit on whitespace alone, and so does a commit of
    // one milestone and one group entry.
    const milestone = '.hotsheet2/milestones/7K3M9P2QXA.json';
    put(resolve(f.repo, milestone), '{\n  "title": "Toolchain 2.0",\n  "state": "open"\n}\n');
    run('git', ['add', milestone], f.repo);
    run('git', ['commit', '-q', '--only', '-m', 'Create milestone Toolchain 2.0', '--', milestone], f.repo, env);
    put(resolve(f.repo, '.hotsheet2/groups/7K3M9P2QXB.json'), '{\n  "name": "Sprint"\n}\n');
    put(resolve(f.repo, milestone), '{\n  "title": "Toolchain 2.0",\n  "state": "closed"\n}\n');
    run('git', ['add', '.hotsheet2'], f.repo);
    run('git', ['commit', '-q', '-m', 'Registries'], f.repo, env);
    assert.equal(existsSync(log), false);
    // Whitespace still fails a milestone-only commit.
    put(resolve(f.repo, milestone), '{"title": "Bad", "state": "open"}  \n');
    run('git', ['add', milestone], f.repo);
    assert.throws(() => run('git', ['commit', '-q', '--only', '-m', 'Bad', '--', milestone], f.repo, env));
    run('git', ['reset', '-q'], f.repo);
    run('git', ['checkout', '-q', '--', milestone], f.repo);
    // The registry-only fast-forward reaches main without the gate or a reservation.
    run('git', ['push', '-q', 'origin', 'main'], f.repo, env);
    assert.equal(remoteMain(), run('git', ['rev-parse', 'HEAD'], f.repo).trim());
    assert.equal(existsSync(log), false);
    // A file beside the registry directory is not a registry entry: the gate runs and refuses.
    const published = remoteMain();
    put(resolve(f.repo, '.hotsheet2/milestones/notes/7K3M9P2QXC.json'), '{}\n');
    run('git', ['add', '.hotsheet2/milestones/notes/7K3M9P2QXC.json'], f.repo);
    run('git', ['-c', `core.hooksPath=${noHooks}`, 'commit', '-q', '-m', 'Nested'], f.repo);
    assert.throws(() => run('git', ['push', '-q', 'origin', 'main'], f.repo, env));
    assert.equal(remoteMain(), published);
  } finally {
    f.dispose();
  }
});

test('HS2-0BP0G8 pre-push lets a merge-pending-only push skip the gate but nothing else', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const bin = resolve(f.root, 'bin');
    // The main-integration window runs through zsh; failing it proves main never takes the fast path.
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nexit 1\n');
    const log = resolve(f.root, 'gate.log');
    executable(
      resolve(f.repo, 'scripts/check.sh'),
      '#!/bin/sh\nprintf "check\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\nexit 1\n',
    );
    run('git', ['add', 'scripts/check.sh'], f.repo);
    run('git', ['commit', '-q', '-m', 'Failing fixture gate'], f.repo);
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '-q', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    run('git', ['push', '-q', 'origin', 'main'], f.repo);
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
    };
    const noHooks = resolve(f.root, 'no-hooks');
    mkdirSync(noHooks);
    const commit = (name) => {
      put(resolve(f.repo, name), `${name}\n`);
      run('git', ['add', name], f.repo);
      run('git', ['-c', `core.hooksPath=${noHooks}`, 'commit', '-q', '-m', name], f.repo);
    };
    const heads = () =>
      run('git', ['for-each-ref', '--format=%(refname:short)', 'refs/heads'], remote).trim().split('\n').sort();
    const tip = (ref) => run('git', ['rev-parse', ref], remote).trim();

    // Creating, then advancing, one parking branch sends code without the gate.
    commit('one.ts');
    const push = (refs) => run('git', ['push', '-q', 'origin', ...refs], f.repo, env);
    push(['HEAD:refs/heads/merge-pending/HS-ONE']);
    commit('two.ts');
    push(['HEAD:refs/heads/merge-pending/HS-ONE']);
    assert.equal(tip('merge-pending/HS-ONE'), run('git', ['rev-parse', 'HEAD'], f.repo).trim());
    // Several parking branches, including a delete, in one push also skip it.
    push(['HEAD:refs/heads/merge-pending/HS-TWO', 'HEAD:refs/heads/merge-pending/HS-THREE']);
    push([':refs/heads/merge-pending/HS-THREE']);
    assert.deepEqual(heads(), ['main', 'merge-pending/HS-ONE', 'merge-pending/HS-TWO']);
    assert.equal(existsSync(log), false);

    // A push that also updates any other branch runs the gate, and the failing gate blocks it all.
    commit('three.ts');
    assert.throws(() => push(['HEAD:refs/heads/merge-pending/HS-ONE', 'HEAD:refs/heads/feature']));
    assert.equal(readFileSync(log, 'utf8'), 'check\n');
    assert.deepEqual(heads(), ['main', 'merge-pending/HS-ONE', 'merge-pending/HS-TWO']);
    // Main never takes the fast path, alone or beside a parking branch.
    assert.throws(() => push(['HEAD:refs/heads/main']));
    assert.throws(() => push(['HEAD:refs/heads/main', 'HEAD:refs/heads/merge-pending/HS-ONE']));
    assert.notEqual(tip('main'), run('git', ['rev-parse', 'HEAD'], f.repo).trim());
  } finally {
    f.dispose();
  }
});

test('HS2-JEC9P8 skips the gate when an unreserved push updates no refs', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '-q', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    const push = ['push', '-q', 'origin', 'HEAD:refs/heads/merge-pending/HS-ONE'];
    run('git', push, f.repo);
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);

    const log = resolve(f.root, 'gate.log');
    executable(
      resolve(f.repo, 'scripts/check.sh'),
      '#!/bin/sh\nprintf "check\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\nexit 1\n',
    );
    const env = testGitEnv();
    delete env.HOTSHEET_MAIN_WINDOW_TOKEN;
    env.HOTSHEET_HOOK_TEST_LOG = log;

    run('git', push, f.repo, env);
    assert.equal(existsSync(log), false);
    assert.throws(
      () => run('git', push, f.repo, { ...env, HOTSHEET_MAIN_WINDOW_TOKEN: 'test-window' }),
      /Main integration permits exactly one ref update/,
    );
    assert.equal(existsSync(log), false);
  } finally {
    f.dispose();
  }
});

test('HS2-12K3FN pre-push lets a delete-only push of non-main branches skip the gate', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const bin = resolve(f.root, 'bin');
    executable(resolve(bin, 'zsh'), '#!/bin/sh\nexit 1\n');
    const log = resolve(f.root, 'gate.log');
    executable(
      resolve(f.repo, 'scripts/check.sh'),
      '#!/bin/sh\nprintf "check\\n" >> "$HOTSHEET_HOOK_TEST_LOG"\nexit 1\n',
    );
    run('git', ['add', 'scripts/check.sh'], f.repo);
    run('git', ['commit', '-q', '-m', 'Failing fixture gate'], f.repo);
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '-q', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    run(
      'git',
      [
        'push',
        '-q',
        'origin',
        'main',
        'main:refs/heads/merge-pending/HS-ONE',
        'main:refs/heads/merge-pending/HS-TWO',
        'main:refs/heads/merge-pending/HS-THREE',
      ],
      f.repo,
    );
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const env = {
      ...testGitEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      HOTSHEET_HOOK_TEST_LOG: log,
    };
    const heads = () =>
      run('git', ['for-each-ref', '--format=%(refname:short)', 'refs/heads'], remote).trim().split('\n').sort();
    // Deleting one, then two branches in one push, sends no code: no gate, no main window.
    run('git', ['push', '-q', 'origin', '--delete', 'merge-pending/HS-ONE'], f.repo, env);
    run('git', ['push', '-q', 'origin', '--delete', 'merge-pending/HS-TWO', 'merge-pending/HS-THREE'], f.repo, env);
    assert.deepEqual(heads(), ['main']);
    assert.equal(existsSync(log), false);
    // A push that also sends commits is gated, and the failing gate blocks the delete too.
    const noHooks = resolve(f.root, 'no-hooks');
    mkdirSync(noHooks);
    run(
      'git',
      ['-c', `core.hooksPath=${noHooks}`, 'push', '-q', 'origin', 'main:refs/heads/merge-pending/HS-FOUR'],
      f.repo,
    );
    put(resolve(f.repo, 'code.ts'), 'code\n');
    run('git', ['add', 'code.ts'], f.repo);
    run('git', ['-c', `core.hooksPath=${noHooks}`, 'commit', '-q', '-m', 'Code'], f.repo);
    assert.throws(() =>
      run('git', ['push', '-q', 'origin', 'HEAD:refs/heads/feature', ':refs/heads/merge-pending/HS-FOUR'], f.repo, env),
    );
    assert.equal(readFileSync(log, 'utf8'), 'check\n');
    assert.deepEqual(heads(), ['main', 'merge-pending/HS-FOUR']);
    // Deleting main never takes the fast path.
    assert.throws(() => run('git', ['push', '-q', 'origin', '--delete', 'main'], f.repo, env));
    assert.deepEqual(heads(), ['main', 'merge-pending/HS-FOUR']);
  } finally {
    f.dispose();
  }
});

test('HS2-WRNJXN refuses to delete a local branch whose commits are on no remote branch', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const remote = resolve(f.root, 'remote.git');
    run('git', ['init', '-q', '--bare', remote], f.root);
    run('git', ['remote', 'add', 'origin', remote], f.repo);
    run('git', ['push', '-q', 'origin', 'main'], f.repo);
    run('git', ['config', 'core.hooksPath', '.githooks'], f.repo);
    const branches = () =>
      run('git', ['for-each-ref', '--format=%(refname:short)', 'refs/heads'], f.repo).trim().split('\n').sort();
    const commitOn = (branch, file) => {
      run('git', ['switch', '-q', '-c', branch, 'main'], f.repo);
      put(resolve(f.repo, file), `${file}\n`);
      run('git', ['add', file], f.repo);
      run('git', ['-c', `core.hooksPath=${resolve(f.root, 'none')}`, 'commit', '-q', '-m', file], f.repo);
      run('git', ['switch', '-q', 'main'], f.repo);
    };
    const refused = (args, env) =>
      assert.throws(
        () => run('git', args, f.repo, env),
        (error) => /HS2-WRNJXN: refusing to delete branch 'handoff'/.test(String(error.stderr)),
      );

    // An unpushed handoff cannot be deleted, alone or with -D, and keeps its branch.
    commitOn('handoff', 'work.txt');
    refused(['branch', '-D', 'handoff']);
    refused(['update-ref', '-d', 'refs/heads/handoff']);
    assert.deepEqual(branches(), ['handoff', 'main']);

    // A rename keeps the commits reachable, so it is allowed; the renamed branch is still guarded.
    run('git', ['branch', '-m', 'handoff', 'renamed'], f.repo);
    run('git', ['branch', '-m', 'renamed', 'handoff'], f.repo);
    refused(['branch', '-D', 'handoff']);

    // Another local branch holding the same commits keeps them reachable, so that delete is allowed.
    run('git', ['branch', 'copy', 'handoff'], f.repo);
    run('git', ['branch', '-D', 'copy'], f.repo);
    refused(['branch', '-D', 'handoff']);

    // Once pushed (as merge-pending/<SLUG>), the delete goes through.
    run('git', ['push', '-q', 'origin', 'handoff:refs/heads/merge-pending/HS-ONE'], f.repo);
    run('git', ['branch', '-D', 'handoff'], f.repo);
    assert.deepEqual(branches(), ['main']);

    // A branch whose patch reached the remote main by cherry-pick is shipped too.
    commitOn('picked', 'picked.txt');
    const tip = run('git', ['rev-parse', 'picked'], f.repo).trim();
    put(resolve(f.repo, 'main.txt'), 'main\n');
    run('git', ['add', 'main.txt'], f.repo);
    run('git', ['-c', `core.hooksPath=${resolve(f.root, 'none')}`, 'commit', '-q', '-m', 'main moves on'], f.repo);
    run('git', ['-c', `core.hooksPath=${resolve(f.root, 'none')}`, 'cherry-pick', tip], f.repo);
    run('git', ['-c', `core.hooksPath=${resolve(f.root, 'none')}`, 'push', '-q', 'origin', 'main'], f.repo);
    assert.notEqual(run('git', ['rev-parse', 'main'], f.repo).trim(), tip);
    run('git', ['branch', '-D', 'picked'], f.repo);
    assert.deepEqual(branches(), ['main']);

    // A deliberate discard names the override for that one command.
    commitOn('handoff', 'discard.txt');
    refused(['branch', '-D', 'handoff']);
    run('git', ['branch', '-D', 'handoff'], f.repo, { ...testGitEnv(), HOTSHEET_ALLOW_UNSHIPPED_BRANCH_DELETE: '1' });
    assert.deepEqual(branches(), ['main']);

    // Ordinary commits and branch creation are untouched by the hook.
    commitOn('later', 'later.txt');
    assert.deepEqual(branches(), ['later', 'main']);
  } finally {
    f.dispose();
  }
});

test('HS2-MRQDJW a failed patch comparison cannot authorize a branch deletion', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const git = (...args) => run('git', args, f.repo).trim();
    const base = git('rev-parse', 'main');
    git('switch', '-q', '-c', 'handoff');
    put(resolve(f.repo, 'handoff.txt'), 'synthetic handoff\n');
    git('add', 'handoff.txt');
    git('commit', '-q', '-m', 'Handoff patch');
    const tip = git('rev-parse', 'handoff');

    git('switch', '-q', 'main');
    git('commit', '-q', '--allow-empty', '-m', 'Main diverges');
    git('cherry-pick', tip);
    const published = git('rev-parse', 'main');
    assert.notEqual(published, tip);

    const hook = resolve(f.repo, '.githooks/reference-transaction');
    const original = readFileSync(hook, 'utf8');
    // An empty revision list is evidence only when the comparison succeeds.
    const fault = `git() {
  if [[ "$1" == rev-list && "$4" == refs/remotes/broken/main...* ]]; then
    return 17
  fi
  command git "$@"
}
`;
    const injected = original.replace('set -uo pipefail\n', `set -uo pipefail\n${fault}`);
    assert.notEqual(injected, original);
    executable(hook, injected);
    git('update-ref', 'refs/remotes/broken/main', base);
    git('config', 'core.hooksPath', '.githooks');

    assert.throws(() => git('branch', '-D', 'handoff'), /HS2-WRNJXN: refusing to delete branch 'handoff'/);
    assert.equal(git('rev-parse', 'handoff'), tip);

    git('update-ref', 'refs/remotes/good/main', published);
    git('branch', '-D', 'handoff');
    assert.equal(git('for-each-ref', '--format=%(refname)', 'refs/heads/handoff'), '');
  } finally {
    f.dispose();
  }
});

test('HS2-5XM9BT keeps a merge with a unique resolution even when its parents are published', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const git = (...args) => run('git', args, f.repo).trim();
    const base = git('rev-parse', 'main');
    const parent = (branch) => {
      git('switch', '-q', '-c', branch, base);
      put(resolve(f.repo, 'conflict.txt'), `${branch}\n`);
      git('add', 'conflict.txt');
      git('commit', '-q', '-m', branch);
      return git('rev-parse', 'HEAD');
    };
    const left = parent('left');
    const right = parent('right');

    git('switch', '-q', 'main');
    const resolution = (label) => {
      put(resolve(f.repo, 'conflict.txt'), `${label}\n`);
      git('add', 'conflict.txt');
      return git('commit-tree', git('write-tree'), '-p', left, '-p', right, '-m', label);
    };
    const published = resolution('published resolution');
    const tip = resolution('local handoff resolution');
    assert.equal(git('show', '-s', '--format=%P', published), git('show', '-s', '--format=%P', tip));
    assert.notEqual(git('rev-parse', `${published}^{tree}`), git('rev-parse', `${tip}^{tree}`));

    const tracking = 'refs/remotes/origin/main';
    git('update-ref', tracking, published);
    git('branch', 'handoff', tip);
    git('config', 'core.hooksPath', '.githooks');
    assert.throws(() => git('branch', '-D', 'handoff'), /HS2-WRNJXN: refusing to delete branch 'handoff'/);
    assert.equal(git('rev-parse', 'handoff'), tip);

    git('update-ref', tracking, tip);
    git('branch', '-D', 'handoff');
    assert.equal(git('for-each-ref', '--format=%(refname)', 'refs/heads/handoff'), '');
  } finally {
    f.dispose();
  }
});

test('HS2-FTH4JP packs an unpublished branch without allowing its deletion', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const git = (...args) => run('git', args, f.repo).trim();
    const ref = 'refs/heads/unpublished';
    const loose = resolve(f.repo, '.git', ref);
    const packed = resolve(f.repo, '.git/packed-refs');
    const base = git('rev-parse', 'main');
    const tip = git('commit-tree', `${base}^{tree}`, '-p', base, '-m', 'Unpublished handoff');
    const advanced = git('commit-tree', `${tip}^{tree}`, '-p', tip, '-m', 'Later unpublished handoff');
    const checkPacked = (oid) => assert.ok(readFileSync(packed, 'utf8').split('\n').includes(`${oid} ${ref}`));
    const refuseDeletes = (oid) => {
      assert.throws(() => git('branch', '-D', 'unpublished'), /HS2-WRNJXN: refusing to delete branch 'unpublished'/);
      assert.throws(() => git('update-ref', '-d', ref, oid), /HS2-WRNJXN: refusing to delete branch 'unpublished'/);
      assert.equal(git('rev-parse', ref), oid);
    };
    git('update-ref', ref, tip);
    git('config', 'core.hooksPath', '.githooks');

    git('-C', f.repo, '-c', 'maintenance.auto=false', 'pack-refs', '--all', '--no-prune');
    checkPacked(tip);
    assert.equal(readFileSync(loose, 'utf8').trim(), tip);
    refuseDeletes(tip);

    git('-C', f.repo, '-c', 'maintenance.auto=false', 'pack-refs', '--all', '--prune');
    checkPacked(tip);
    assert.equal(existsSync(loose), false);
    refuseDeletes(tip);

    // A newer loose tip must remain protected even with a shadow in the packed file.
    git('update-ref', ref, advanced, tip);
    checkPacked(tip);
    assert.equal(readFileSync(loose, 'utf8').trim(), advanced);
    refuseDeletes(advanced);

    git('maintenance', 'run', '--task=pack-refs');
    checkPacked(advanced);
    assert.equal(existsSync(loose), false);
    assert.equal(git('rev-parse', ref), advanced);
  } finally {
    f.dispose();
  }
});

test('HS2-39Y68J forced renames protect each tip before Git removes its name', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const git = (...args) => run('git', args, f.repo).trim();
    const makeBranch = (name) => {
      git('switch', '-q', '-c', name, 'main');
      git('commit', '-q', '--allow-empty', '-m', name);
      return git('rev-parse', 'HEAD');
    };
    const sourceTip = makeBranch('source');
    const destinationTip = makeBranch('destination');
    git('switch', '-q', 'source');
    git('config', 'core.hooksPath', '.githooks');

    git('branch', '-m', 'source-renamed');
    assert.equal(git('symbolic-ref', '--short', 'HEAD'), 'source-renamed');
    assert.equal(git('rev-parse', 'source-renamed'), sourceTip);
    git('switch', '-q', 'main');
    git('-C', f.repo, 'branch', '-q', '--move', 'source-renamed', 'source');
    assert.equal(git('rev-parse', 'source'), sourceTip);

    const move = (...options) => git('branch', ...options, 'source', 'destination');
    for (const options of [['-M'], ['--move', '--force'], ['-f', '-m']]) {
      assert.throws(() => move(...options), /HS2-WRNJXN: refusing to delete branch 'source'/);
      assert.equal(git('rev-parse', 'source'), sourceTip);
      assert.equal(git('rev-parse', 'destination'), destinationTip);
    }

    git('branch', 'source-backup', 'source');
    assert.throws(() => move('-M'), /HS2-WRNJXN: refusing to delete branch 'destination'/);
    assert.equal(git('rev-parse', 'source-backup'), sourceTip);
    assert.equal(git('rev-parse', 'destination'), destinationTip);

    git('update-ref', 'refs/heads/source', sourceTip);
    git('branch', 'destination-backup', 'destination');
    move('-M');
    assert.equal(git('for-each-ref', '--format=%(refname)', 'refs/heads/source'), '');
    assert.equal(git('rev-parse', 'destination'), sourceTip);
    assert.equal(git('rev-parse', 'source-backup'), sourceTip);
    assert.equal(git('rev-parse', 'destination-backup'), destinationTip);
  } finally {
    f.dispose();
  }
});

test('HS2-J80X5W a transaction must leave a ref that retains each deleted tip', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const git = (...args) => run('git', args, f.repo).trim();
    const base = git('rev-parse', 'main');
    git('switch', '-q', '-c', 'handoff');
    put(resolve(f.repo, 'handoff.txt'), 'synthetic handoff\n');
    git('add', 'handoff.txt');
    git('commit', '-q', '-m', 'Handoff patch');
    const tip = git('rev-parse', 'handoff');
    const descendant = git('commit-tree', `${tip}^{tree}`, '-p', tip, '-m', 'Retains handoff');
    git('switch', '-q', 'main');
    git('branch', 'copy', 'handoff');
    git('config', 'core.hooksPath', '.githooks');

    const transact = (...updates) =>
      execFileSync('git', ['update-ref', '--stdin'], {
        cwd: f.repo,
        env: testGitEnv(),
        input: ['start', ...updates, 'prepare', 'commit', ''].join('\n'),
        encoding: 'utf8',
        stdio: ['pipe', 'pipe', 'pipe'],
      });
    const handoff = 'refs/heads/handoff';
    const copy = 'refs/heads/copy';
    const removeHandoff = `delete ${handoff}`;
    const removeCopy = `delete ${copy}`;
    const refused = (...updates) => {
      assert.throws(() => transact(...updates), /HS2-WRNJXN: refusing to delete branch 'handoff'/);
      assert.equal(git('rev-parse', handoff), tip);
      assert.equal(git('rev-parse', copy), tip);
    };

    refused(removeHandoff, removeCopy);
    refused(removeHandoff, `update ${copy} ${base} ${tip}`);

    const tracking = 'refs/remotes/origin/main';
    git('update-ref', tracking, tip);
    refused(removeHandoff, removeCopy, `update ${tracking} ${base} ${tip}`);
    refused(removeHandoff, removeCopy, `delete ${tracking}`);
    assert.equal(git('rev-parse', tracking), tip);
    git('update-ref', '-d', tracking);

    git('symbolic-ref', tracking, copy);
    refused(removeHandoff, removeCopy);
    assert.equal(git('symbolic-ref', tracking), copy);
    git('update-ref', '--no-deref', '-d', tracking);

    const exact = 'refs/heads/exact';
    transact(removeHandoff, removeCopy, `create ${exact} ${tip}`);
    assert.equal(git('for-each-ref', '--format=%(refname)', handoff, copy), '');
    assert.equal(git('rev-parse', exact), tip);

    const next = 'refs/heads/descendant';
    transact(`delete ${exact}`, `create ${next} ${descendant}`);
    assert.equal(git('for-each-ref', '--format=%(refname)', exact), '');
    assert.equal(git('rev-parse', next), descendant);
    git('merge-base', '--is-ancestor', tip, next);
  } finally {
    f.dispose();
  }
});
