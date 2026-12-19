import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { readBatchJournal, requireJournalMain } from './batch-publication-journal.mjs';
import { isCovered, latestGreenRun } from './ci-gate.mjs';
import { reconcilePublished } from './integration-batch.mjs';
import { integrationRecordPath } from './integration-record.mjs';
import {
  acceptedHooksPath,
  declaresReleaseTrain,
  gateDiagnostics,
  heartbeatTolerates,
  inspectCompletionEpochCandidate,
  inspectCompletionPublication,
  prepareCompletionEpochCandidate,
  readWindow,
  releaseTrainGate,
  selectedSourceStore,
  TransientGitError,
  trainRefusal,
  verifyMainPush,
  verifySerialCompletionPublication,
} from './main-integration-window.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const source = resolve(dirname(fileURLToPath(import.meta.url)), '..');
/** The last `limit` characters of a captured stream, for a failure message. */
const outputTail = (text, limit = 8000) => {
  const value = String(text ?? '').trimEnd();
  return value.length > limit ? `…${value.slice(-limit)}` : value;
};
/**
 * HS2-A516X3: a failed fixture command reports its exit status, signal, and stderr and stdout
 * tails, so an interrupted setup can be told from a publisher or ref failure. The fixtures are
 * synthetic, so the output carries no customer content.
 */
function commandFailure(program, args, error) {
  return new Error(
    `${[program, ...args].join(' ')} failed: exit status ${error.status ?? 'none'}, signal ${
      error.signal ?? 'none'
    }\n--- stderr ---\n${outputTail(error.stderr)}\n--- stdout ---\n${outputTail(error.stdout)}`,
    { cause: error },
  );
}
const run = (program, args, cwd, env = withoutGitRepositoryEnv(process.env), input) => {
  try {
    return execFileSync(program, args, { cwd, env, input, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] }).trim();
  } catch (error) {
    throw commandFailure(program, args, error);
  }
};
const put = (path, contents, executable = false) => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, contents);
  if (executable) chmodSync(path, 0o755);
};
const gateScript = `#!/bin/sh
tree=$(git rev-parse 'HEAD^{tree}')
if [ "$1" = '--plan' ]; then
  test "$#" -eq 4 && test "$2" = '--smoke' && test "$3" = '--base' || exit 1
  head=$(git rev-parse HEAD)
  key=$(printf '%s\n' "$tree" "$4" | shasum -a 256 | cut -d ' ' -f 1)
  printf '{"mode":"smoke","head":"%s","tree":"%s","base":"%s","key":"%s","dirty":false,"checks":[{"cwd":".","command":"synthetic smoke"}]}\n' "$head" "$tree" "$4" "$key"
  exit 0
fi
verify=0
if [ "\${1:-}" = '--verify-receipt' ]; then verify=1; shift; fi
selection=$(printf '%s\\n' "$@" | shasum -a 256 | cut -c 1-12)
marker=$(git rev-parse --git-path "test-gate-$tree-$selection")
if [ "$verify" -eq 1 ]; then
  # HS2-CV0JC8: ordinary push only verifies; hold that check while the push holds main.
  if [ -n "\${HS2_TEST_HOLD:-}" ] && [ -f "$HS2_TEST_HOLD" ] && git show-ref --exists refs/hotsheet/main-integration-window; then
    printf '%s\\n' "$$" > "$HS2_TEST_STARTED"
    while [ -f "$HS2_TEST_HOLD" ]; do sleep 0.1; done
  fi
  printf 'verify\\n' >> "$HS2_TEST_VERIFY_LOG"
  test -f "$marker"; exit
fi
if [ -f "$marker" ]; then exit 0; fi
printf 'gate\\n' >> "$HS2_TEST_GATE_LOG"
if [ -n "\${HS2_TEST_HOLD:-}" ]; then
  printf '%s\\n' "$$" > "$HS2_TEST_STARTED"
  while [ -f "$HS2_TEST_HOLD" ]; do sleep 0.1; done
fi
if [ -f "$HS2_TEST_FAIL" ]; then exit 1; fi
touch "$marker"
`;

function fixture() {
  const root = mkdtempSync(resolve(tmpdir(), 'hs2-bnd42n-'));
  const repo = resolve(root, 'repo');
  const remote = resolve(root, 'remote.git');
  const bin = resolve(root, 'bin');
  mkdirSync(repo);
  run('git', ['init', '-b', 'main'], repo);
  run('git', ['config', 'user.name', 'Hot Sheet Test'], repo);
  run('git', ['config', 'user.email', 'test@invalid.example'], repo);
  for (const path of [
    'scripts/push.sh',
    'scripts/batch-publication-journal.mjs',
    'scripts/main-integration-window.mjs',
    'scripts/main-integration-options.mjs',
    'scripts/integration-record.mjs',
    'scripts/ci-gate.mjs',
    'clients/web/scripts/repository-env.mjs',
    '.githooks/pre-commit',
    '.githooks/pre-push',
  ]) {
    const target = resolve(repo, path);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(resolve(source, path), target);
    if (path.endsWith('.sh') || path.includes('.githooks/')) chmodSync(target, 0o755);
  }
  for (const path of ['clients/web', 'migrator', 'spikes/kerf-webawesome'])
    mkdirSync(resolve(repo, path), { recursive: true });
  put(resolve(repo, 'scripts/check.sh'), gateScript, true);
  put(resolve(repo, 'seed'), 'seed\n');
  run(
    'git',
    [
      'add',
      'scripts/push.sh',
      'scripts/batch-publication-journal.mjs',
      'scripts/main-integration-window.mjs',
      'scripts/main-integration-options.mjs',
      'scripts/integration-record.mjs',
      'scripts/ci-gate.mjs',
      'clients/web/scripts/repository-env.mjs',
      '.githooks/pre-commit',
      '.githooks/pre-push',
      'scripts/check.sh',
      'seed',
    ],
    repo,
  );
  run('git', ['commit', '-m', 'Synthetic fixture'], repo);
  run('git', ['init', '--bare', '-b', 'main', remote], root);
  run('git', ['remote', 'add', 'origin', remote], repo);
  put(
    resolve(bin, 'zsh'),
    // Linux runners have no /bin/zsh; the wrapped commands are POSIX sh (HS2-KKDZF4).
    '#!/bin/sh\nif [ "$2" = "npm run format:check" ]; then exit 0; fi\nif [ -x /bin/zsh ]; then exec /bin/zsh "$@"; fi\nexec /bin/sh "$@"\n',
    true,
  );
  const env = {
    ...withoutGitRepositoryEnv(process.env),
    PATH: `${bin}:${process.env.PATH}`,
    // HS2-QKF0KQ: retain login-shell initialization without restoring Terminal session output.
    SHELL_SESSIONS_DISABLE: '1',
    HS2_TEST_GATE_LOG: resolve(root, 'gate.log'),
    HS2_TEST_VERIFY_LOG: resolve(root, 'verify.log'),
    HS2_TEST_FAIL: resolve(root, 'fail'),
    HS2_TEST_HOLD: '',
    HS2_TEST_STARTED: resolve(root, 'started'),
  };
  run('git', ['config', 'core.hooksPath', '.githooks'], repo);
  return { root, repo, remote, env, dispose: () => rmSync(root, { recursive: true, force: true }) };
}

function commit(repo, path, env) {
  put(resolve(repo, path), `${path}\n`);
  run('git', ['add', path], repo, env);
  return run('git', ['commit', '-m', `Synthetic ${path}`], repo, env);
}

/** HS2-CV0JC8: run the push's selected gate first, as an operator must, then push. */
function gated(f, args = [], env = f.env, cwd = f.repo) {
  const gateArgs = [];
  for (let index = 0; index < args.length; index++) if (args[index] === '--gate-arg') gateArgs.push(args[++index]);
  run('bash', ['scripts/check.sh', ...gateArgs], cwd, env);
  return run('bash', ['scripts/push.sh', ...args], cwd, env);
}

function runAsync(program, args, cwd, env) {
  const child = spawn(program, args, { cwd, env, detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
  let output = '';
  child.stdout.on('data', (part) => {
    output += part;
  });
  child.stderr.on('data', (part) => {
    output += part;
  });
  return {
    child,
    completed: new Promise((done) => child.once('close', (code) => done({ code, output }))),
  };
}

/**
 * Wait for the fixture marker, or fail with the push's output if it exits first.
 * The test's own timeout bounds the wait; a fixed attempt cap timed out under full-gate load (HS2-Z5NYGH).
 */
async function waitForFile(path, running, milestone = 'its gate started') {
  let closed;
  void running.completed.then((result) => {
    closed = result;
  });
  while (!existsSync(path)) {
    if (closed) throw new Error(`push exited (${closed.code}) before ${milestone}:\n${closed.output}`);
    await new Promise((done) => setTimeout(done, 100));
  }
}

test(
  'HS2-W110HQ release or replacement after lookup preserves one immutable reservation snapshot',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    const ref = 'refs/hotsheet/main-integration-window';
    try {
      const value = {
        version: 1,
        token: 'synthetic-original',
        pid: process.pid,
        expiresAt: Date.now() + 60_000,
        phase: 'gating',
        remote: 'origin',
        target: 'refs/heads/main',
        head: run('git', ['rev-parse', 'HEAD'], f.repo),
        tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
      };
      const oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, JSON.stringify(value));
      const replacement = run(
        'git',
        ['hash-object', '-w', '--stdin'],
        f.repo,
        f.env,
        JSON.stringify({ ...value, token: 'synthetic-replacement' }),
      );
      for (const next of [null, replacement]) {
        run('git', ['update-ref', ref, oid], f.repo);
        let lookups = 0;
        const snapshot = readWindow(f.repo, (repo, args) => {
          lookups++;
          const result = spawnSync('git', args, {
            cwd: repo,
            env: withoutGitRepositoryEnv(process.env),
            encoding: 'utf8',
          });
          assert.equal(result.status, 0, result.stderr);
          if (next) run('git', ['update-ref', ref, next, oid], repo);
          else run('git', ['update-ref', '-d', ref, oid], repo);
          return result;
        });
        assert.deepEqual(snapshot, { oid, value });
        assert.equal(lookups, 1);
        assert.equal(readWindow(f.repo)?.value.token ?? null, next ? 'synthetic-replacement' : null);
      }
    } finally {
      f.dispose();
    }
  },
);

test('HS2-W110HQ absent reservations differ from Git failures and malformed snapshots', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    assert.equal(readWindow(f.repo), null);
    assert.throws(() => readWindow(f.repo, () => ({ status: 128, stderr: 'synthetic failure' })), /Cannot read/);
    assert.throws(
      () => readWindow(f.repo, () => ({ status: null, error: new Error('synthetic spawn failure') })),
      /Cannot read/,
    );
    assert.throws(() => readWindow(f.repo, () => ({ status: 0, stdout: 'not-an-object-id' })), /invalid object id/);
    const ref = 'refs/hotsheet/main-integration-window';
    for (const contents of ['not json', JSON.stringify({ version: 99 })]) {
      const oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, contents);
      run('git', ['update-ref', ref, oid], f.repo);
      assert.throws(() => readWindow(f.repo));
    }
  } finally {
    f.dispose();
  }
});

test('HS2-822EVF retries one transient ref read and keeps a valid reservation', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  const ref = 'refs/hotsheet/main-integration-window';
  try {
    const value = {
      version: 1,
      token: 'synthetic-transient',
      pid: process.pid,
      expiresAt: Date.now() + 60_000,
      phase: 'gating',
      remote: 'origin',
      target: 'refs/heads/main',
      head: run('git', ['rev-parse', 'HEAD'], f.repo),
      tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
    };
    const oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, JSON.stringify(value));
    run('git', ['update-ref', ref, oid], f.repo, f.env);
    let reads = 0;
    const result = readWindow(f.repo, (repo, args) => {
      reads++;
      if (reads === 1) return { status: 128, stderr: 'synthetic transient read failure' };
      return spawnSync('git', args, { cwd: repo, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' });
    });
    assert.equal(reads, 2);
    assert.deepEqual(result, { oid, value });
    assert.throws(
      () => readWindow(f.repo, () => ({ status: 128, stderr: 'persistent synthetic failure' })),
      /Cannot read main integration ref: persistent synthetic failure/,
    );
    assert.deepEqual(
      readWindow(f.repo, (repo, args) => {
        const result = spawnSync('git', args, {
          cwd: repo,
          env: withoutGitRepositoryEnv(process.env),
          encoding: 'utf8',
        });
        return { ...result, stderr: 'benign Git warning' };
      }),
      { oid, value },
    );
  } finally {
    f.dispose();
  }
});

test('HS2-822EVF selects the linked ticket store and preserves an explicit source override', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const store = resolve(f.root, 'tickets');
    assert.equal(selectedSourceStore(f.repo), f.repo);
    put(resolve(f.repo, '.hotsheet2/store'), `${store}\n`);
    assert.equal(selectedSourceStore(f.repo), store);
    assert.equal(selectedSourceStore(f.repo, f.repo), f.repo);
    put(resolve(f.repo, '.hotsheet2/store'), 'relative/store\n');
    assert.throws(() => selectedSourceStore(f.repo), /absolute store path/);
  } finally {
    f.dispose();
  }
});

test(
  "HS2-67N8SJ a linked worktree uses the shipping checkout's store link before the repo path",
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      const store = resolve(f.root, 'tickets');
      const worktree = resolve(f.root, 'worktree');
      run('git', ['worktree', 'add', '-q', '-b', 'side', worktree], f.repo, f.env);
      // Neither checkout links a store: the worktree path is the fallback.
      assert.equal(selectedSourceStore(worktree), worktree);
      // The shipping checkout's link (git common dir parent) applies to the worktree.
      put(resolve(f.repo, '.hotsheet2/store'), `${store}\n`);
      assert.equal(selectedSourceStore(worktree), store);
      // The worktree's own link and an explicit --source-store still win, in that order.
      const own = resolve(f.root, 'own-tickets');
      put(resolve(worktree, '.hotsheet2/store'), `${own}\n`);
      assert.equal(selectedSourceStore(worktree), own);
      assert.equal(selectedSourceStore(worktree, f.repo), f.repo);
      rmSync(resolve(worktree, '.hotsheet2'), { recursive: true });
      // A malformed shipping link is refused, never silently replaced by the repo path.
      put(resolve(f.repo, '.hotsheet2/store'), 'relative/store\n');
      assert.throws(() => selectedSourceStore(worktree), /absolute store path/);
      // The shipping root resolver is injectable; the shipping checkout itself is not re-read.
      assert.equal(
        selectedSourceStore(worktree, null, () => worktree),
        worktree,
      );
    } finally {
      f.dispose();
    }
  },
);

for (const shape of [
  'absent',
  'valid_blob',
  'empty',
  'malformed_text',
  'short_oid',
  'nonhex_40',
  'zero_40',
  'missing_object_40',
  'dangling_symref',
  'cyclic_symref',
  'invalid_symref_target',
  'valid_symref',
  'directory_at_ref',
  'invalid_packed_oid',
])
  test(`HS2-BYDMV4 real Git physical ref ${shape} cannot disguise corruption as absence`, ROOT_TEST_OPTIONS, () => {
    const f = fixture(),
      ref = 'refs/hotsheet/main-integration-window';
    try {
      const value = {
        version: 1,
        token: 'synthetic-physical-ref',
        pid: process.pid,
        expiresAt: Date.now() + 60_000,
        phase: 'gating',
        remote: 'origin',
        target: 'refs/heads/main',
        head: run('git', ['rev-parse', 'HEAD'], f.repo),
        tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
      };
      const oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, JSON.stringify(value)),
        path = resolve(f.repo, run('git', ['rev-parse', '--git-path', ref], f.repo));
      const contents = {
        empty: '',
        malformed_text: 'not an object\n',
        short_oid: `${oid.slice(0, 12)}\n`,
        nonhex_40: `${'g'.repeat(40)}\n`,
        zero_40: `${'0'.repeat(40)}\n`,
        missing_object_40: `${'1'.repeat(40)}\n`,
        dangling_symref: 'ref: refs/hotsheet/missing\n',
        cyclic_symref: `ref: ${ref}\n`,
        invalid_symref_target: 'ref: refs/hotsheet/invalid..target\n',
      };
      if (Object.hasOwn(contents, shape)) put(path, contents[shape]);
      else if (shape === 'valid_blob') run('git', ['update-ref', ref, oid], f.repo);
      else if (shape === 'valid_symref') {
        run('git', ['update-ref', 'refs/hotsheet/valid-target', oid], f.repo);
        run('git', ['symbolic-ref', ref, 'refs/hotsheet/valid-target'], f.repo);
      } else if (shape === 'directory_at_ref') mkdirSync(path, { recursive: true });
      else if (shape === 'invalid_packed_oid')
        put(
          resolve(f.repo, run('git', ['rev-parse', '--git-path', 'packed-refs'], f.repo)),
          `${'g'.repeat(40)} ${ref}\n`,
        );
      if (shape === 'absent') assert.equal(readWindow(f.repo), null, shape);
      else if (shape === 'valid_blob' || shape === 'valid_symref')
        assert.deepEqual(readWindow(f.repo), { oid, value }, shape);
      else assert.throws(() => readWindow(f.repo), undefined, shape);
    } finally {
      f.dispose();
    }
  });

test('HS2-BYDMV4 unresolved lookup diagnostics and subprocess faults cannot become absence', ROOT_TEST_OPTIONS, () => {
  for (const result of [
    { status: 1, stderr: 'synthetic diagnostic in any language' },
    { status: 1, stderr: '\n' },
    { status: 1, stdout: '\n' },
    { status: 1, error: new Error('synthetic timeout') },
    { status: 1, signal: 'SIGKILL' },
    { status: null, error: new Error('synthetic spawn failure') },
    { status: 128 },
    { status: 0, stdout: 'invalid-object-id' },
  ]) {
    const queries = [];
    assert.throws(
      () =>
        readWindow('unused', (_repo, args) => {
          queries.push(args[0]);
          return result;
        }),
      /Cannot read/,
    );
    // HS2-822EVF retries a failed read once; HS2-Z8189B: count the fallback, not the retry.
    assert.ok(!queries.includes('show-ref'), 'a hard lookup failure never invokes the existence fallback');
    assert.ok(
      queries.every((command) => command === 'rev-parse') && queries.length <= 2,
      `at most one retried read: ${queries.join(', ')}`,
    );
  }
});

test('HS2-BYDMV4 fallback uses typed absence and rejects unsupported or failed capability', ROOT_TEST_OPTIONS, () => {
  const ref = 'refs/hotsheet/main-integration-window';
  const f = fixture();
  try {
    for (const stderr of ['', 'ordinary typed-missing diagnostic without language interpretation']) {
      const calls = [];
      assert.equal(
        readWindow(f.repo, (_repo, args) => {
          calls.push(args);
          return calls.length === 1 ? { status: 1, stdout: '', stderr: '' } : { status: 2, stderr };
        }),
        null,
      );
      assert.deepEqual(calls, [
        ['rev-parse', '--verify', '--quiet', ref],
        ['show-ref', '--exists', ref],
      ]);
    }
    for (const result of [
      { status: 1, stderr: 'synthetic lookup failure' },
      { status: 129, stderr: 'synthetic unsupported option' },
      { status: null, error: new Error('synthetic spawn failure') },
      { status: 2, error: new Error('synthetic timeout') },
      { status: 2, signal: 'SIGTERM' },
      { status: 2, stdout: 'unexpected output' },
      { status: 0, stderr: 'synthetic diagnostic' },
      { status: 0, stdout: 'unexpected output' },
    ]) {
      let calls = 0;
      assert.throws(() => readWindow('unused', () => (++calls === 1 ? { status: 1 } : result)), /Cannot determine/);
      assert.equal(calls, 2);
    }
  } finally {
    f.dispose();
  }
});

test(
  'HS2-BYDMV4 a new owner between unresolved lookup and existence requires a fresh snapshot',
  ROOT_TEST_OPTIONS,
  () => {
    for (const release of [false, true]) {
      const f = fixture(),
        ref = 'refs/hotsheet/main-integration-window';
      try {
        const value = {
          version: 1,
          token: 'synthetic-raced-owner',
          pid: process.pid,
          expiresAt: Date.now() + 60_000,
          phase: 'gating',
          remote: 'origin',
          target: 'refs/heads/main',
          head: run('git', ['rev-parse', 'HEAD'], f.repo),
          tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
        };
        const oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, JSON.stringify(value));
        let queries = 0;
        const read = () =>
          readWindow(f.repo, (repo, args) => {
            const result = spawnSync('git', args, {
              cwd: repo,
              env: withoutGitRepositoryEnv(process.env),
              encoding: 'utf8',
            });
            if (++queries === 1) {
              assert.equal(result.status, 1);
              assert.equal(result.stderr, '');
              run('git', ['update-ref', ref, oid], repo);
              if (release) run('git', ['update-ref', '-d', ref, oid], repo);
            }
            return result;
          });
        if (release) assert.equal(read(), null);
        else {
          assert.throws(read, (error) => error.constructor.name === 'UnresolvedWindowError');
          assert.deepEqual(readWindow(f.repo), { oid, value });
        }
        assert.equal(queries, 2);
      } finally {
        f.dispose();
      }
    }
  },
);

test('HS2-BYDMV4 malformed blobs and nonblob objects remain hard failures', ROOT_TEST_OPTIONS, () => {
  const f = fixture(),
    ref = 'refs/hotsheet/main-integration-window';
  try {
    for (const contents of ['not JSON', JSON.stringify({ version: 99 })]) {
      const oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, contents);
      run('git', ['update-ref', ref, oid], f.repo);
      assert.throws(() => readWindow(f.repo));
    }
    run('git', ['update-ref', ref, 'HEAD'], f.repo);
    assert.throws(() => readWindow(f.repo));
  } finally {
    f.dispose();
  }
});

/** Test-owned quiet lookup faults and optional real competing CAS; other Git operations stay real. */
function unresolvedRefEnvironment(f, persistent = false) {
  const realGit = run('sh', ['-c', 'command -v git'], f.repo, f.env),
    lookup = resolve(f.root, 'unresolved-lookup'),
    present = resolve(f.root, 'presence-observed');
  put(
    resolve(f.root, 'bin/git'),
    `#!/bin/sh
if [ "$#" -eq 4 ] && [ "$1" = rev-parse ] && [ "$2" = --verify ] && [ "$3" = --quiet ] && [ "$4" = refs/hotsheet/main-integration-window ]; then
  if { [ -z "$HS2_TEST_REF_CAS_FAILURE" ] || [ -e "$HS2_TEST_REF_CAS_FAILURE" ]; } && { [ "$HS2_TEST_REF_PERSISTENT" = 1 ] || [ ! -e "$HS2_TEST_REF_LOOKUP" ]; }; then
    : > "$HS2_TEST_REF_LOOKUP"
    exit 1
  fi
  : > "$HS2_TEST_REF_RESOLVED"
fi
if [ "$#" -eq 3 ] && [ "$1" = show-ref ] && [ "$2" = --exists ] && [ "$3" = refs/hotsheet/main-integration-window ]; then
  : > "$HS2_TEST_REF_PRESENT"
fi
if [ -n "$HS2_TEST_REF_CAS_FAILURE" ] && [ ! -e "$HS2_TEST_REF_CAS_FAILURE" ] && [ "$#" -eq 6 ] && [ "$1" = -c ] && [ "$2" = core.filesRefLockTimeout=1000 ] && [ "$3" = update-ref ] && [ "$4" = refs/hotsheet/main-integration-window ]; then
  "$HS2_TEST_REAL_GIT" update-ref "$4" "$HS2_TEST_REF_COMPETITOR" "$6" || exit 1
  "$HS2_TEST_REAL_GIT" "$@"
  result_code=$?
  printf '%s\\n' "$result_code" > "$HS2_TEST_REF_CAS_FAILURE"
  exit "$result_code"
fi
exec "$HS2_TEST_REAL_GIT" "$@"
`,
    true,
  );
  return {
    ...f.env,
    HS2_TEST_REAL_GIT: realGit,
    HS2_TEST_REF_LOOKUP: lookup,
    HS2_TEST_REF_PRESENT: present,
    HS2_TEST_REF_PERSISTENT: persistent ? '1' : '0',
    HS2_TEST_REF_RESOLVED: resolve(f.root, 'resolved-lookup'),
    HS2_TEST_REF_CAS_FAILURE: '',
    HS2_TEST_REF_COMPETITOR: '',
  };
}

function expiredRef(f) {
  // HS2-CV0JC8: the gate passed on this tree before the push; its run is not the push's gate.
  run('bash', ['scripts/check.sh'], f.repo, { ...f.env, HS2_TEST_GATE_LOG: resolve(f.root, 'earlier-gate.log') });
  const ref = 'refs/hotsheet/main-integration-window',
    head = run('git', ['rev-parse', 'HEAD'], f.repo),
    value = {
      version: 1,
      token: 'synthetic-expired-owner',
      pid: process.pid,
      expiresAt: 0,
      phase: 'gating',
      remote: 'origin',
      target: 'refs/heads/main',
      head,
      tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
    },
    oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, JSON.stringify(value));
  run('git', ['update-ref', ref, oid], f.repo);
  return { oid, head, ref };
}

test(
  'HS2-BYDMV4 actual push retries unresolved presence and replaces only its fresh captured owner',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      const { head, ref } = expiredRef(f),
        env = unresolvedRefEnvironment(f),
        module = new URL('./main-integration-window.mjs', import.meta.url).href;
      // Exercise shipped pushMain and real push/hooks after launch, keeping this query fault in its env.
      run(
        process.execPath,
        [
          '--input-type=module',
          '-e',
          `
import { pushMain } from ${JSON.stringify(module)};
await pushMain(${JSON.stringify(f.repo)}, []);
`,
        ],
        f.repo,
        env,
      );
      assert.equal(readFileSync(env.HS2_TEST_REF_LOOKUP, 'utf8'), '');
      assert.equal(readFileSync(env.HS2_TEST_REF_PRESENT, 'utf8'), '');
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head);
      assert.equal(readWindow(f.repo), null);
      assert.throws(() => run('git', ['show-ref', '--verify', ref], f.repo));
    } finally {
      f.dispose();
    }
  },
);

test(
  'HS2-BYDMV4 existing acquisition budget expires with an actionable unresolved-ref error',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      const { oid, ref } = expiredRef(f),
        env = unresolvedRefEnvironment(f, true),
        module = new URL('./main-integration-window.mjs', import.meta.url).href,
        program = `
import { existsSync } from 'node:fs';
import { pushMain } from ${JSON.stringify(module)};
const originalNow = Date.now;
const started = originalNow();
// Advance only after the real existence query was reached, never before admission began.
Date.now = () => existsSync(process.env.HS2_TEST_REF_PRESENT) ? started + 10 * 60_000 + 1 : started;
try { await pushMain(${JSON.stringify(f.repo)}, []); }
catch (error) { console.error(error.message); process.exitCode = 1; }
finally { Date.now = originalNow; }
`;
      const result = spawnSync(process.execPath, ['--input-type=module', '-e', program], {
        cwd: f.repo,
        env,
        encoding: 'utf8',
        timeout: 15_000,
      });
      assert.ifError(result.error);
      assert.equal(result.status, 1);
      assert.equal(result.signal, null);
      assert.match(
        result.stderr,
        /Timed out resolving the main integration reservation ref; inspect the ref for corruption/,
      );
      assert.equal(run('git', ['rev-parse', ref], f.repo), oid);
      assert.equal(existsSync(env.HS2_TEST_GATE_LOG), false);
      assert.equal(
        spawnSync('git', ['show-ref', '--exists', 'refs/heads/main'], {
          cwd: f.remote,
          env: withoutGitRepositoryEnv(process.env),
        }).status,
        2,
      );
    } finally {
      f.dispose();
    }
  },
);

test('HS2-BYDMV4 owner verification cannot retry or grant authority to unresolved presence', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const { oid, head, ref } = expiredRef(f),
      env = unresolvedRefEnvironment(f, true),
      module = new URL('./main-integration-window.mjs', import.meta.url).href,
      program = `
import { verifyMainPush } from ${JSON.stringify(module)};
try { verifyMainPush(${JSON.stringify(f.repo)}, 'synthetic-expired-owner', 'origin', 'refs/heads/main', ${JSON.stringify(head)}, ${JSON.stringify('0'.repeat(40))}); }
catch (error) { console.error(error.message); process.exitCode = 1; }
`;
    const result = spawnSync(process.execPath, ['--input-type=module', '-e', program], {
      cwd: f.repo,
      env,
      encoding: 'utf8',
      timeout: 15_000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, 1);
    assert.equal(result.signal, null);
    assert.match(result.stderr, /Main integration ref exists but its reservation is unresolved/);
    assert.equal(run('git', ['rev-parse', ref], f.repo), oid);
    assert.equal(existsSync(env.HS2_TEST_GATE_LOG), false);
  } finally {
    f.dispose();
  }
});

test('HS2-BYDMV4 a clean live-owner read resets unresolved expiry to ordinary contention', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const { oid: expiredOid, head, ref } = expiredRef(f),
      env = unresolvedRefEnvironment(f),
      module = new URL('./main-integration-window.mjs', import.meta.url).href,
      value = {
        version: 1,
        token: 'synthetic-live-owner',
        pid: process.pid,
        expiresAt: Date.now() + 20 * 60_000,
        phase: 'gating',
        remote: 'origin',
        target: 'refs/heads/main',
        head,
        tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
      },
      oid = run('git', ['hash-object', '-w', '--stdin'], f.repo, env, JSON.stringify(value));
    run('git', ['update-ref', ref, oid, expiredOid], f.repo);
    const program = `
import { existsSync } from 'node:fs';
import { pushMain } from ${JSON.stringify(module)};
const originalNow = Date.now, started = originalNow();
// The second lookup is real and synchronous; advance only once that normal read is reached.
Date.now = () => existsSync(process.env.HS2_TEST_REF_RESOLVED) ? started + 10 * 60_000 + 1 : started;
try { await pushMain(${JSON.stringify(f.repo)}, []); }
catch (error) { console.error(error.message); process.exitCode = 1; }
finally { Date.now = originalNow; }
`;
    const result = spawnSync(process.execPath, ['--input-type=module', '-e', program], {
      cwd: f.repo,
      env,
      encoding: 'utf8',
      timeout: 15_000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, 1);
    assert.equal(result.signal, null);
    assert.match(result.stderr, /Timed out waiting for the local main integration window/);
    assert.doesNotMatch(result.stderr, /Timed out resolving/);
    for (const marker of [env.HS2_TEST_REF_LOOKUP, env.HS2_TEST_REF_PRESENT, env.HS2_TEST_REF_RESOLVED])
      assert.equal(readFileSync(marker, 'utf8'), '');
    assert.equal(run('git', ['rev-parse', ref], f.repo), oid);
    assert.equal(existsSync(env.HS2_TEST_GATE_LOG), false);
    assert.equal(
      spawnSync('git', ['show-ref', '--exists', 'refs/heads/main'], {
        cwd: f.remote,
        env: withoutGitRepositoryEnv(process.env),
      }).status,
      2,
    );
  } finally {
    f.dispose();
  }
});

test('HS2-BYDMV4 a failed real CAS with unresolved reread stays inside acquisition retry', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const { head, ref } = expiredRef(f),
      env = unresolvedRefEnvironment(f),
      module = new URL('./main-integration-window.mjs', import.meta.url).href,
      value = {
        version: 1,
        token: 'synthetic-competing-expired-owner',
        pid: process.pid,
        expiresAt: 0,
        phase: 'gating',
        remote: 'origin',
        target: 'refs/heads/main',
        head,
        tree: run('git', ['rev-parse', 'HEAD^{tree}'], f.repo),
      };
    env.HS2_TEST_REF_COMPETITOR = run('git', ['hash-object', '-w', '--stdin'], f.repo, env, JSON.stringify(value));
    env.HS2_TEST_REF_CAS_FAILURE = resolve(f.root, 'actual-cas-failure');
    const result = spawnSync(
      process.execPath,
      [
        '--input-type=module',
        '-e',
        `
import { pushMain } from ${JSON.stringify(module)};
await pushMain(${JSON.stringify(f.repo)}, []);
`,
      ],
      { cwd: f.repo, env, encoding: 'utf8', timeout: 15_000 },
    );
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.signal, null);
    assert.match(readFileSync(env.HS2_TEST_REF_CAS_FAILURE, 'utf8'), /^[1-9]\d*\n$/);
    assert.equal(readFileSync(env.HS2_TEST_REF_LOOKUP, 'utf8'), '');
    assert.equal(readFileSync(env.HS2_TEST_REF_PRESENT, 'utf8'), '');
    // HS2-CV0JC8: the push verified the earlier receipt and ran no gate itself.
    assert.equal(existsSync(env.HS2_TEST_GATE_LOG), false);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head);
    assert.equal(readWindow(f.repo), null);
    assert.throws(() => run('git', ['show-ref', '--verify', ref], f.repo));
  } finally {
    f.dispose();
  }
});

test('HS2-BND42N expired owner is replaced and its ref is released', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    run('git', ['config', 'core.hooksPath', resolve(f.repo, '.githooks')], f.repo);
    gated(f);
    commit(f.repo, 'next', f.env);
    const head = run('git', ['rev-parse', 'HEAD'], f.repo);
    const tree = run('git', ['rev-parse', 'HEAD^{tree}'], f.repo);
    const old = JSON.stringify({
      version: 1,
      token: 'expired',
      pid: 1,
      expiresAt: 0,
      phase: 'gating',
      remote: 'origin',
      target: 'refs/heads/main',
      head,
      tree,
    });
    const blob = run('git', ['hash-object', '-w', '--stdin'], f.repo, f.env, old);
    run('git', ['update-ref', 'refs/hotsheet/main-integration-window', blob], f.repo);
    assert.throws(
      () => verifyMainPush(f.repo, 'expired', 'origin', 'refs/heads/main', head, '0'.repeat(40)),
      /lost or expired/,
    );
    gated(f);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head);
    assert.throws(() => run('git', ['show-ref', '--verify', 'refs/hotsheet/main-integration-window'], f.repo));
  } finally {
    f.dispose();
  }
});

test('HS2-BND42N remote writer rejects the push before it verifies', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    gated(f);
    commit(f.repo, 'local', f.env);
    const writer = resolve(f.root, 'writer');
    run('git', ['clone', f.remote, writer], f.root);
    run('git', ['config', 'user.name', 'Remote Test'], writer);
    run('git', ['config', 'user.email', 'remote@invalid.example'], writer);
    commit(writer, 'remote', f.env);
    run('git', ['push', 'origin', 'main'], writer);
    const tip = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    assert.throws(() => run('bash', ['scripts/push.sh'], f.repo, f.env), /not an ancestor/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), tip);
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\n');
  } finally {
    f.dispose();
  }
});

test('HS2-BND42N a live pool fences standalone push without mutating its state', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const canonical = realpathSync(f.repo);
    const projectId = `repo-${createHash('sha256').update(canonical).digest('hex').slice(0, 12)}`;
    const sourceId = createHash('sha256').update(canonical).digest('hex');
    const state = JSON.stringify({
      version: 6,
      project_id: projectId,
      source_id: sourceId,
      stopped: null,
      integrator: { id: 'i', generation: 'g', expires_at: Math.floor(Date.now() / 1000) + 600 },
      assignments: {},
    });
    const pool = resolve(f.repo, '.git/hotsheet-coordination/state.json');
    put(pool, state);
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    assert.throws(() => run('bash', ['scripts/push.sh'], f.repo, f.env));
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\n');
    run('bash', ['scripts/push.sh', '--integrator-id', 'i', '--integrator-session', 'g'], f.repo, f.env);
    assert.equal(readFileSync(pool, 'utf8'), state);
  } finally {
    f.dispose();
  }
});

test('HS2-822EVF standalone push uses the linked store for pool authority', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const store = resolve(f.root, 'tickets');
    mkdirSync(store);
    put(resolve(f.repo, '.gitignore'), '/.hotsheet2/store\n');
    run('git', ['add', '.gitignore'], f.repo, f.env);
    run('git', ['commit', '-m', 'Ignore local store link'], f.repo, f.env);
    put(resolve(f.repo, '.hotsheet2/store'), `${store}\n`);
    const canonical = realpathSync(f.repo);
    const state = JSON.stringify({
      version: 9,
      project_id: `repo-${createHash('sha256').update(canonical).digest('hex').slice(0, 12)}`,
      source_id: createHash('sha256').update(realpathSync(store)).digest('hex'),
      integrator: null,
      assignments: {},
    });
    put(resolve(f.repo, '.git/hotsheet-coordination/state.json'), state);
    gated(f, ['--standalone']);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), run('git', ['rev-parse', 'HEAD'], f.repo));
  } finally {
    f.dispose();
  }
});

test('HS2-Q390N2 explicit standalone push skips local gate but verifies its reservation', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    put(f.env.HS2_TEST_FAIL, 'fail gate if it runs\n');
    const head = run('git', ['rev-parse', 'HEAD'], f.repo);
    run('bash', ['scripts/push.sh', '--standalone', '--skip-tests'], f.repo, f.env);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head);
    assert.equal(existsSync(f.env.HS2_TEST_GATE_LOG), false);
    assert.equal(existsSync(f.env.HS2_TEST_VERIFY_LOG), false);
    assert.equal(readWindow(f.repo), null);
  } finally {
    f.dispose();
  }
});

test('HS2-CV0JC8 ordinary push verifies a precomputed receipt and never runs the gate', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const remoteBefore = () =>
      spawnSync('git', ['rev-parse', '--verify', '--quiet', 'refs/heads/main'], {
        cwd: f.remote,
        env: withoutGitRepositoryEnv(process.env),
        encoding: 'utf8',
      }).stdout.trim();
    // No receipt: refused before main is reserved, naming the exact gate command to run.
    const missing = spawnSync('bash', ['scripts/push.sh', '--gate-arg', '--full'], {
      cwd: f.repo,
      env: f.env,
      encoding: 'utf8',
    });
    assert.notEqual(missing.status, 0);
    assert.match(missing.stderr, /No exact-tree gate receipt/);
    assert.match(
      missing.stderr,
      /scripts\/check\.sh --full --test-plan <reviewed\.json>/,
      'the refusal names the exact gate command',
    );
    assert.equal(existsSync(f.env.HS2_TEST_GATE_LOG), false, 'push never runs the gate');
    assert.equal(readWindow(f.repo), null, 'nothing was reserved');
    assert.equal(remoteBefore(), '');

    // A receipt for another selection is not this push's receipt.
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    assert.throws(
      () => run('bash', ['scripts/push.sh', '--gate-arg', '--full'], f.repo, f.env),
      /No exact-tree gate receipt/,
    );
    assert.equal(remoteBefore(), '');

    // The matching receipt pushes without a gate run.
    run('bash', ['scripts/check.sh', '--full'], f.repo, f.env);
    run('bash', ['scripts/push.sh', '--gate-arg', '--full'], f.repo, f.env);
    assert.equal(remoteBefore(), run('git', ['rev-parse', 'HEAD'], f.repo));
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\n');

    // A changed tree after the receipt needs its own gate run.
    commit(f.repo, 'changed', f.env);
    assert.throws(
      () => run('bash', ['scripts/push.sh', '--gate-arg', '--full'], f.repo, f.env),
      /No exact-tree gate receipt/,
    );
    assert.notEqual(remoteBefore(), run('git', ['rev-parse', 'HEAD'], f.repo));
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\n');
  } finally {
    f.dispose();
  }
});

test('HS2-BND42N ticket phase advances at the gate and confirmed-push boundaries', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const cli = resolve(f.root, 'bin/hotsheet-cli');
    const phases = resolve(f.root, 'phases.log');
    put(
      cli,
      '#!/bin/sh\nwhile [ "$#" -gt 0 ]; do\n  if [ "$1" = "--started-phase" ]; then printf "%s\\n" "$2" >> "$HS2_TEST_PHASES"; exit 0; fi\n  shift\ndone\nexit 1\n',
      true,
    );
    const env = { ...f.env, HOTSHEET_MAIN_WINDOW_CLI: cli, HS2_TEST_PHASES: phases };
    gated(f, ['--gate-arg', '--ticket', '--gate-arg', 'HS2-BND42N'], env);
    assert.equal(readFileSync(phases, 'utf8'), 'integrating\nfinal_testing\n');
  } finally {
    f.dispose();
  }
});

test('HS2-TXBXTT standalone push verifies its qualified ticket before editing either phase', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const cli = resolve(f.root, 'bin/hotsheet-cli');
    const phases = resolve(f.root, 'phases.log');
    const store = resolve(f.root, 'ticket-store');
    const otherStore = resolve(f.root, 'other-ticket-store');
    mkdirSync(store);
    mkdirSync(otherStore);
    put(
      cli,
      [
        '#!/bin/sh',
        '[ "$HOTSHEET_NATIVE_SECRETS" = deny ] || exit 1',
        'if [ "$1" = "-C" ] && [ "$2" = "$HS2_TEST_STORE" ]; then',
        '  case "$3" in',
        '    providers) printf "%s" "$HS2_TEST_PROVIDER"; exit ;;',
        '    provider-get) [ "$4" = local ] || exit 1; printf "%s" "$HS2_TEST_TICKET"; exit ;;',
        '  esac',
        'fi',
        'if [ "$1" = edit ] && [ "$2" = "$HS2_TEST_NATIVE_ID" ] && [ "$3" = "-C" ] && [ "$4" = "$HS2_TEST_STORE" ]; then',
        '  [ "$5" = "--started-phase" ] || exit 1',
        '  printf "%s\\n" "$6" >> "$HS2_TEST_PHASES"',
        '  exit',
        'fi',
        'exit 1',
        '',
      ].join('\n'),
      true,
    );
    const nativeId = '01M80000000000000000000000';
    const provider = { provider: 'git', connection_id: 'local', locator: store };
    const ticket = {
      connection_id: 'local',
      native_id: nativeId,
      qualified_id: `local:${nativeId}`,
      slug: 'HS2-TXBXTT',
    };
    const env = {
      ...f.env,
      HOTSHEET_MAIN_WINDOW_CLI: cli,
      HS2_TEST_PHASES: phases,
      HS2_TEST_STORE: store,
      HS2_TEST_NATIVE_ID: nativeId,
      HS2_TEST_PROVIDER: JSON.stringify([provider]),
      HS2_TEST_TICKET: JSON.stringify(ticket),
    };
    const args = (ref) => ['--standalone', '--source-store', store, '--gate-arg', '--ticket', '--gate-arg', ref];
    const remoteTip = () => run('git', ['for-each-ref', '--format=%(objectname)', 'refs/heads/main'], f.remote);
    for (const wrongProvider of [
      { ...provider, locator: otherStore },
      { ...provider, provider: 'github' },
    ]) {
      assert.throws(
        () => gated(f, args(ticket.qualified_id), { ...env, HS2_TEST_PROVIDER: JSON.stringify([wrongProvider]) }),
        /Git connection does not match the selected ticket store/,
      );
    }
    assert.throws(
      () =>
        gated(f, args(ticket.qualified_id), {
          ...env,
          HS2_TEST_TICKET: JSON.stringify({ ...ticket, qualified_id: `different:${nativeId}` }),
        }),
      /returned ticket identity does not match/,
    );
    assert.equal(existsSync(phases), false);
    assert.equal(remoteTip(), '');
    assert.equal(readWindow(f.repo), null);

    gated(f, args(ticket.qualified_id), env);
    assert.equal(remoteTip(), run('git', ['rev-parse', 'HEAD'], f.repo));
    assert.equal(readFileSync(phases, 'utf8'), 'integrating\nfinal_testing\n');

    commit(f.repo, 'qualified-slug', f.env);
    gated(f, args('local:HS2-TXBXTT'), env);
    assert.equal(remoteTip(), run('git', ['rev-parse', 'HEAD'], f.repo));
    assert.equal(readFileSync(phases, 'utf8'), 'integrating\nfinal_testing\nintegrating\nfinal_testing\n');
  } finally {
    f.dispose();
  }
});

test('HS2-BND42N full selection is verified again inside the push hook', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    gated(f, ['--gate-arg', '--full']);
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\n');
    // HS2-CV0JC8: before the reservation, inside it, and in the pre-push hook; never a gate run.
    assert.equal(readFileSync(f.env.HS2_TEST_VERIFY_LOG, 'utf8'), 'verify\nverify\nverify\n');
  } finally {
    f.dispose();
  }
});

test(
  'HS2-BND42N a remote writer during the reserved verification fails the second preflight',
  { timeout: 60_000 },
  async () => {
    const f = fixture();
    let running;
    try {
      gated(f);
      commit(f.repo, 'local', f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      const writer = resolve(f.root, 'writer');
      run('git', ['clone', f.remote, writer], f.root);
      run('git', ['config', 'user.name', 'Remote Test'], writer);
      run('git', ['config', 'user.email', 'remote@invalid.example'], writer);
      commit(writer, 'remote', f.env);
      const hold = resolve(f.root, 'hold');
      put(hold, 'hold');
      running = runAsync('bash', ['scripts/push.sh'], f.repo, { ...f.env, HS2_TEST_HOLD: hold });
      await waitForFile(f.env.HS2_TEST_STARTED, running);
      run('git', ['push', 'origin', 'main'], writer);
      const tip = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
      rmSync(hold);
      const result = await running.completed;
      assert.notEqual(result.code, 0, result.output);
      assert.match(result.output, /not an ancestor/);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), tip);
    } finally {
      if (running?.child.exitCode === null)
        try {
          process.kill(-running.child.pid, 'SIGTERM');
        } catch {
          /* exited */
        }
      f.dispose();
    }
  },
);

test(
  'HS2-BND42N a changed local HEAD during the reserved verification cannot be pushed',
  { timeout: 60_000 },
  async () => {
    const f = fixture();
    let running;
    try {
      gated(f);
      const remoteBase = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
      commit(f.repo, 'first', f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      const hold = resolve(f.root, 'hold');
      put(hold, 'hold');
      running = runAsync('bash', ['scripts/push.sh'], f.repo, { ...f.env, HS2_TEST_HOLD: hold });
      await waitForFile(f.env.HS2_TEST_STARTED, running);
      commit(f.repo, 'changed', f.env);
      rmSync(hold);
      const result = await running.completed;
      assert.notEqual(result.code, 0, result.output);
      assert.match(result.output, /checked-out HEAD|Checked-out main changed|No exact-tree gate receipt/);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), remoteBase);
    } finally {
      if (running?.child.exitCode === null)
        try {
          process.kill(-running.child.pid, 'SIGTERM');
        } catch {
          /* exited */
        }
      f.dispose();
    }
  },
);

test('HS2-BND42N two worktrees serialize the push and reject the superseded writer', { timeout: 60_000 }, async () => {
  const f = fixture();
  let first;
  let second;
  try {
    gated(f);
    const other = resolve(f.root, 'other');
    run('git', ['worktree', 'add', '-b', 'contender', other], f.repo);
    for (const path of ['clients/web', 'migrator', 'spikes/kerf-webawesome'])
      mkdirSync(resolve(other, path), { recursive: true });
    commit(f.repo, 'first', f.env);
    commit(other, 'second', f.env);
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    run('bash', ['scripts/check.sh'], other, f.env);
    const hold = resolve(f.root, 'hold');
    put(hold, 'hold');
    first = runAsync('bash', ['scripts/push.sh'], f.repo, { ...f.env, HS2_TEST_HOLD: hold });
    await waitForFile(f.env.HS2_TEST_STARTED, first);
    const reservation = readWindow(f.repo);
    assert.ok(reservation, 'the first push holds the window');
    const observed = resolve(f.root, 'contender-observed-reservation');
    const realGit = run('sh', ['-c', 'command -v git'], f.repo, f.env);
    put(
      resolve(f.root, 'bin/git'),
      `#!/bin/sh
if [ "$1" = cat-file ] && [ "$2" = blob ] && [ -n "\${HS2_TEST_CONTENDED_TOKEN:-}" ]; then
  result=$("${realGit}" "$@") || exit "$?"
  case "$result" in
    *\\"token\\":\\""$HS2_TEST_CONTENDED_TOKEN"\\"*) : > "$HS2_TEST_CONTENDED_MARKER" ;;
  esac
  printf '%s\\n' "$result"
  exit
fi
exec "${realGit}" "$@"
`,
      true,
    );
    second = runAsync('bash', ['scripts/push.sh', 'origin', 'HEAD:main'], other, {
      ...f.env,
      HS2_TEST_CONTENDED_TOKEN: reservation.value.token,
      HS2_TEST_CONTENDED_MARKER: observed,
    });
    // HS2-PVYAFZ: the contender must observe the live reservation before we release it.
    await waitForFile(observed, second, 'it read the first reservation');
    // The second push waits for the reservation; neither push runs a gate itself.
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\ngate\n');
    rmSync(hold);
    const [winner, loser] = await Promise.all([first.completed, second.completed]);
    assert.equal(winner.code, 0, winner.output);
    assert.notEqual(loser.code, 0, loser.output);
    assert.match(loser.output, /not an ancestor/);
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\ngate\n');
  } finally {
    for (const running of [first, second])
      if (running?.child.exitCode === null)
        try {
          process.kill(-running.child.pid, 'SIGTERM');
        } catch {
          /* exited */
        }
    f.dispose();
  }
});

test(
  "HS2-Z333GJ accepts only this repository's .githooks, absolute or relative, from the checkout and its worktrees",
  ROOT_TEST_OPTIONS,
  () => {
    const root = realpathSync(mkdtempSync(resolve(tmpdir(), 'hs2-z333gj-')));
    try {
      const repo = resolve(root, 'repo'),
        worktree = resolve(root, 'linked'),
        env = {
          ...withoutGitRepositoryEnv(process.env),
          GIT_AUTHOR_NAME: 't',
          GIT_AUTHOR_EMAIL: 't@example.invalid',
          GIT_COMMITTER_NAME: 't',
          GIT_COMMITTER_EMAIL: 't@example.invalid',
        };
      mkdirSync(repo);
      run('git', ['init', '-q', '-b', 'main'], repo, env);
      put(resolve(repo, '.githooks/pre-push'), '#!/bin/sh\n', true);
      run('git', ['add', '.'], repo, env);
      run('git', ['commit', '-q', '-m', 'hooks'], repo, env);
      run('git', ['worktree', 'add', '-q', '--detach', worktree], repo, env);
      put(resolve(root, 'elsewhere/.githooks/pre-push'), '#!/bin/sh\n', true);
      const mainHooks = resolve(repo, '.githooks');
      // The installer's relative path, and the absolute path worktree creation leaves behind.
      for (const place of [repo, worktree]) {
        assert.equal(acceptedHooksPath(place, '.githooks'), true, `relative from ${place}`);
        assert.equal(acceptedHooksPath(place, mainHooks), true, `absolute main hooks from ${place}`);
        // Anything outside this repository's tracked hooks stays refused.
        assert.equal(acceptedHooksPath(place, resolve(root, 'elsewhere/.githooks')), false);
        assert.equal(acceptedHooksPath(place, resolve(root, 'missing')), false);
        assert.equal(acceptedHooksPath(place, resolve(repo, '.git/hooks')), false);
      }
      assert.equal(acceptedHooksPath(worktree, resolve(worktree, '.githooks')), true);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  },
);

test(
  'HS2-RXYJ6G a heartbeat that loses the reservation stops the gate and names why',
  { timeout: 60_000 },
  async () => {
    const f = fixture();
    let running;
    const hold = resolve(f.root, 'hold');
    try {
      gated(f);
      const remoteBase = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
      commit(f.repo, 'heartbeat', f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      put(hold, 'hold');
      running = runAsync('bash', ['scripts/push.sh'], f.repo, {
        ...f.env,
        HS2_TEST_HOLD: hold,
        HOTSHEET_MAIN_WINDOW_HEARTBEAT_MS: '100',
      });
      await waitForFile(f.env.HS2_TEST_STARTED, running);
      // Something outside this push removes the reservation while its gate runs.
      run('git', ['update-ref', '-d', 'refs/hotsheet/main-integration-window'], f.repo);
      // The gate is still held: only the heartbeat can end it.
      const result = await running.completed;
      assert.notEqual(result.code, 0, result.output);
      assert.match(result.output, /heartbeat stopped the push/);
      // HS2-RY0ZMX: the gate's own stop names this window and the heartbeat, not `failed (null)`.
      assert.match(result.output, /check\.sh was stopped by SIGTERM from this window because the heartbeat failed/);
      assert.match(result.output, /Gate processes running when it stopped:/);
      // The deletion can land before the ownership read or during the renewal's compare-and-swap.
      assert.match(result.output, /reservation ref is missing|changed during renewal/);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), remoteBase);
    } finally {
      rmSync(hold, { force: true });
      if (running?.child.exitCode === null)
        try {
          process.kill(-running.child.pid, 'SIGTERM');
        } catch {
          /* exited */
        }
      f.dispose();
    }
  },
);

test('HS2-822EVF a transient heartbeat ref read keeps the gate and push alive', { timeout: 60_000 }, async () => {
  const f = fixture();
  const hold = resolve(f.root, 'hold');
  const glitch = resolve(f.root, 'ref-read-glitch');
  const seen = resolve(f.root, 'ref-read-seen');
  let running;
  try {
    gated(f);
    commit(f.repo, 'transient-ref-read', f.env);
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    const head = run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
    const realGit = run('sh', ['-c', 'command -v git'], f.repo, f.env);
    put(
      resolve(f.root, 'bin/git'),
      `#!/bin/sh
if [ "$1" = rev-parse ] && [ "$2" = --verify ] && [ "$3" = --quiet ] && [ "$4" = refs/hotsheet/main-integration-window ] && [ -f "$HS2_TEST_GLITCH" ]; then
  /bin/rm "$HS2_TEST_GLITCH"
  printf 'seen\\n' > "$HS2_TEST_GLITCH_SEEN"
  printf 'synthetic transient Git read failure\\n' >&2
  exit 128
fi
exec "${realGit}" "$@"
`,
      true,
    );
    put(hold, 'hold');
    running = runAsync('bash', ['scripts/push.sh'], f.repo, {
      ...f.env,
      HS2_TEST_HOLD: hold,
      HS2_TEST_GLITCH: glitch,
      HS2_TEST_GLITCH_SEEN: seen,
      HOTSHEET_MAIN_WINDOW_HEARTBEAT_MS: '500',
    });
    await waitForFile(f.env.HS2_TEST_STARTED, running);
    put(glitch, 'fail the next ref read');
    await waitForFile(seen, running, 'the heartbeat encountered the injected Git read failure');
    rmSync(hold);
    const result = await running.completed;
    assert.equal(result.code, 0, result.output);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head);
  } finally {
    rmSync(hold, { force: true });
    if (running?.child.exitCode === null)
      try {
        process.kill(-running.child.pid, 'SIGTERM');
      } catch {
        /* exited */
      }
    f.dispose();
  }
});

test(
  'HS2-RY0ZMX gate diagnostics list other gates and windows, never this push, with the load',
  ROOT_TEST_OPTIONS,
  () => {
    const listing = [
      `${process.pid} 00:05 node scripts/main-integration-window.mjs push origin main`,
      '4101 12:30 node scripts/local-gate.mjs --ticket HS2-SYNTHETIC',
      '4102 01:02 bash scripts/check.sh',
      '4103 03:00 node unrelated.mjs',
      `4104 00:01 node scripts/local-gate.mjs ${'x'.repeat(300)}`,
    ].join('\n');
    const text = gateDiagnostics(() => ({ status: 0, stdout: `${listing}\n` }));
    const lines = text.split('\n');
    assert.equal(lines[0], 'Gate processes running when it stopped:');
    assert.ok(lines.includes('  4101 12:30 node scripts/local-gate.mjs --ticket HS2-SYNTHETIC'));
    assert.ok(lines.includes('  4102 01:02 bash scripts/check.sh'));
    assert.ok(!text.includes('unrelated.mjs'));
    assert.ok(!text.includes(`${process.pid} 00:05`), 'the push itself is not reported as another gate');
    assert.ok(lines.some((line) => line.startsWith('  4104 ') && line.length === 202 && line.endsWith('…')));
    assert.match(lines.at(-1), /^load average \(1, 5, 15 min\): \d+\.\d{2} \d+\.\d{2} \d+\.\d{2}$/);
    assert.match(
      gateDiagnostics(() => ({ status: 0, stdout: '4103 03:00 node unrelated.mjs\n' })),
      /stopped:\n {2}none\n/,
    );
    assert.match(
      gateDiagnostics(() => ({ status: 1, stdout: '' })),
      /\(process list unavailable\)/,
    );
  },
);

/** The held gate's pid, which also leads its process group (`child()` spawns it detached). */
async function heldGatePid(f, running) {
  await waitForFile(f.env.HS2_TEST_STARTED, running);
  for (;;) {
    const pid = Number(readFileSync(f.env.HS2_TEST_STARTED, 'utf8').trim());
    if (pid > 0) return pid;
    await new Promise((done) => setTimeout(done, 50));
  }
}

for (const signal of ['SIGTERM', 'SIGINT'])
  test(
    `HS2-RY0ZMX a ${signal} to the push names itself as the reason the gate stopped`,
    { timeout: 60_000 },
    async () => {
      const f = fixture();
      let running;
      const hold = resolve(f.root, 'hold');
      try {
        gated(f);
        const remoteBase = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
        commit(f.repo, `signal-${signal}`, f.env);
        run('bash', ['scripts/check.sh'], f.repo, f.env);
        put(hold, 'hold');
        running = runAsync('bash', ['scripts/push.sh'], f.repo, { ...f.env, HS2_TEST_HOLD: hold });
        await heldGatePid(f, running);
        // An agent tool ending a long foreground command signals the push's own group, not the
        // separately detached gate group: only the push's handler can stop the gate.
        process.kill(-running.child.pid, signal);
        const result = await running.completed;
        assert.notEqual(result.code, 0, result.output);
        assert.match(result.output, new RegExp(`push received ${signal} and stopped its gate`));
        assert.match(result.output, /bash scripts\/check\.sh was stopped by SIGTERM from this window/);
        assert.doesNotMatch(result.output, /failed \(null\)/);
        assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), remoteBase);
        assert.equal(
          spawnSync('git', ['show-ref', '--exists', 'refs/hotsheet/main-integration-window'], {
            cwd: f.repo,
            env: withoutGitRepositoryEnv(process.env),
          }).status,
          2,
          'the stopped push releases its reservation',
        );
      } finally {
        rmSync(hold, { force: true });
        if (running?.child.exitCode === null)
          try {
            process.kill(-running.child.pid, 'SIGKILL');
          } catch {
            /* exited */
          }
        f.dispose();
      }
    },
  );

test(
  'HS2-RY0ZMX a gate killed from outside the window is reported as an external signal with running gates',
  { timeout: 60_000 },
  async () => {
    const f = fixture();
    let running;
    const hold = resolve(f.root, 'hold');
    try {
      gated(f);
      const remoteBase = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
      commit(f.repo, 'external', f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      put(hold, 'hold');
      running = runAsync('bash', ['scripts/push.sh'], f.repo, { ...f.env, HS2_TEST_HOLD: hold });
      const gate = await heldGatePid(f, running);
      process.kill(-gate, 'SIGKILL');
      const result = await running.completed;
      assert.notEqual(result.code, 0, result.output);
      assert.match(result.output, /bash scripts\/check\.sh was stopped by SIGKILL from outside this window/);
      assert.doesNotMatch(result.output, /heartbeat stopped the push|push received/);
      // The diagnostic names what else was running so the next occurrence can be attributed.
      assert.match(result.output, /Gate processes running when it stopped:/);
      assert.match(result.output, /load average/);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), remoteBase);
    } finally {
      rmSync(hold, { force: true });
      if (running?.child.exitCode === null)
        try {
          process.kill(-running.child.pid, 'SIGKILL');
        } catch {
          /* exited */
        }
      f.dispose();
    }
  },
);

// HS2-GT57BQ: a live ci-staged pool and its batch ledger in the fixture's coordination directory.
function stagedPool(f, ledger) {
  const canonical = realpathSync(f.repo);
  const directory = resolve(f.repo, '.git/hotsheet-coordination');
  put(
    resolve(directory, 'state.json'),
    JSON.stringify({
      version: 8,
      project_id: `repo-${createHash('sha256').update(canonical).digest('hex').slice(0, 12)}`,
      source_id: createHash('sha256').update(canonical).digest('hex'),
      stopped: null,
      integrator: { id: 'i', generation: 'g', expires_at: Math.floor(Date.now() / 1000) + 600, strategy: 'ci-staged' },
      assignments: {},
    }),
  );
  put(resolve(directory, 'batches.json'), JSON.stringify(ledger));
}

const stagedLedger = (state, sha, tripped = false) => ({
  version: 2,
  batches: { 'batch-1': { id: 'batch-1', state, staging: { branch: 'integration', staged_commit: sha } } },
  breaker: tripped ? { consecutive_red: 2, tripped: { at: 1, reason: 'synthetic' } } : { consecutive_red: 0 },
});

const integrator = ['--integrator-id', 'i', '--integrator-session', 'g'];

test(
  'HS2-FGNNZP seals before a guarded push and replays local batch projections without another push',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      const git = (repo, ...args) => run('git', args, repo, f.env);
      gated(f);
      const base = git(f.repo, 'rev-parse', 'HEAD');
      git(f.repo, 'branch', '--set-upstream-to', 'origin/main', 'main');
      function nextCommit(name) {
        commit(f.repo, name, f.env);
        return git(f.repo, 'rev-parse', 'HEAD');
      }
      const first = nextCommit('batch-first');
      const head = nextCommit('batch-second');
      const batch = {
        id: 'batch-1',
        integrator: 'i',
        generation: 'g',
        state: 'integrating',
        tickets: [
          {
            assignment: 'op-one',
            slug: 'TS-ONE001',
            ticket: { connection_id: 'store', native_id: 'one' },
            source_commit: first,
          },
          {
            assignment: 'op-two',
            slug: 'TS-TWO002',
            ticket: { connection_id: 'store', native_id: 'two' },
            source_commit: head,
          },
        ],
      };
      const ledger = { version: 1, batches: { 'batch-1': batch } };
      stagedPool(f, ledger);
      const statePath = resolve(f.repo, '.git/hotsheet-coordination/state.json');
      const state = JSON.parse(readFileSync(statePath, 'utf8'));
      state.integrator.strategy = 'batch';
      state.assignments = Object.fromEntries(
        batch.tickets.map(({ assignment, source_commit }) => [
          assignment,
          { id: assignment, phase: 'integrating', commit: source_commit },
        ]),
      );
      put(statePath, JSON.stringify(state));
      const review = resolve(f.root, 'review.json');
      const shipping = { 'op-one': [first], 'op-two': [head] };
      put(review, JSON.stringify({ batch: batch.id, shipping }));
      const push = [
        'scripts/push.sh',
        ...integrator,
        '--assignment',
        'op-one',
        '--assignment',
        'op-two',
        '--gate-arg',
        '--smoke',
        '--gate-arg',
        '--base',
        '--gate-arg',
        base,
        '--batch-journal',
        review,
      ];
      const journalName = `${createHash('sha256').update(batch.id).digest('hex')}.json`;
      const reject = resolve(f.root, 'reject-push');
      const seen = resolve(f.root, 'seen-push');
      put(
        resolve(f.remote, 'hooks/pre-receive'),
        '#!/bin/sh\ntest -f "$TEST_JOURNAL" || exit 1\nprintf "push\\n" >> "$TEST_SEEN"\ntest ! -f "$TEST_REJECT"\n',
        true,
      );
      const env = {
        ...f.env,
        TEST_JOURNAL: resolve(f.repo, '.git/hotsheet-batch-journals', journalName),
        TEST_REJECT: reject,
        TEST_SEEN: seen,
      };
      const shallowMetadata = resolve(f.repo, '.git/shallow');
      put(shallowMetadata, '');
      assert.throws(
        () => run('bash', push, f.repo, env),
        /accessible history without local grafts or shallow boundaries/,
      );
      assert.equal(git(f.remote, 'rev-parse', 'refs/heads/main'), base);
      assert.equal(existsSync(env.TEST_JOURNAL), false);
      assert.equal(existsSync(seen), false);
      rmSync(shallowMetadata);
      put(reject, 'reject the first guarded push');
      assert.throws(() => run('bash', push, f.repo, env), /pre-receive hook declined/);
      assert.equal(git(f.remote, 'rev-parse', 'refs/heads/main'), base);
      const sealed = readFileSync(env.TEST_JOURNAL, 'utf8');
      const journal = readBatchJournal(f.repo, batch.id);
      assert.equal(journal.head, head);
      assert.deepEqual(
        journal.members.map((member) => member.shipping),
        [[first], [head]],
      );
      assert.throws(() => requireJournalMain(f.repo, journal), /Actual origin\/main does not equal/);

      put(review, JSON.stringify({ batch: batch.id, shipping: { ...shipping, 'op-one': [head] } }));
      assert.throws(() => run('bash', push, f.repo, env), /different immutable publication journal/);
      assert.equal(readFileSync(env.TEST_JOURNAL, 'utf8'), sealed);
      put(review, JSON.stringify({ batch: batch.id, shipping }));
      rmSync(reject);
      run('bash', push, f.repo, env);
      assert.equal(git(f.remote, 'rev-parse', 'refs/heads/main'), head);
      assert.equal(readFileSync(seen, 'utf8'), 'push\npush\n');

      const options = {
        project: f.repo,
        store: f.repo,
        cli: 'synthetic-cli',
        batch: batch.id,
        mainCommit: head,
        integratorId: 'i',
        integratorSession: 'g',
      };
      const observed = [];
      const reply = (value) => ({ status: 0, stdout: JSON.stringify(value), stderr: '' });
      const command = (binary, args, extra) => {
        if (binary !== options.cli) return spawnSync(binary, args, { ...extra, env, encoding: 'utf8' });
        const task = args[args.indexOf('--project') + 2];
        observed.push(task);
        if (task === 'status') return reply({ state });
        if (task === 'batch-status') return reply(ledger);
        assert.equal(task, 'batch-pushed');
        assert.deepEqual(args.slice(-8), [
          '--main-commit',
          head,
          '--shipping',
          `op-one=${first}`,
          '--shipping',
          `op-two=${head}`,
          '--smoke-check',
          '.::synthetic smoke',
        ]);
        batch.state = 'ci';
        batch.main_commit = head;
        batch.smoke_checks = ['.::synthetic smoke'];
        for (const ticket of batch.tickets) ticket.shipping_commits = shipping[ticket.assignment];
        return reply(batch);
      };
      const path = integrationRecordPath(f.repo, `@${state.project_id}/store:one`, 'op-one');
      put(shallowMetadata, '');
      assert.throws(
        () => reconcilePublished(options, { run: command }),
        /accessible history without local grafts or shallow boundaries/,
      );
      assert.equal(batch.state, 'integrating');
      assert.equal(observed.includes('batch-pushed'), false);
      assert.equal(existsSync(path), false);
      assert.equal(git(f.remote, 'rev-parse', 'refs/heads/main'), head);
      rmSync(shallowMetadata);
      assert.throws(
        () =>
          reconcilePublished(options, {
            run: command,
            recordIntegrationFn: () => {
              throw new Error('interrupted mapping');
            },
          }),
        /interrupted mapping/,
      );
      assert.equal(batch.state, 'ci');
      const recovered = reconcilePublished(options, { run: command });
      assert.deepEqual(reconcilePublished(options, { run: command }), recovered);
      assert.equal(recovered.tickets.length, 2);
      assert.ok(observed.every((task) => ['status', 'batch-status', 'batch-pushed'].includes(task)));
      assert.deepEqual(JSON.parse(readFileSync(path, 'utf8')).shipping_commits, [first]);
      assert.equal(readFileSync(seen, 'utf8'), 'push\npush\n');

      state.integrator.generation = 'replacement';
      assert.throws(() => reconcilePublished(options, { run: command }), /original live ordinary-batch generation/);
      state.integrator.generation = 'g';
      batch.tickets[0].source_commit = head;
      assert.throws(() => reconcilePublished(options, { run: command }), /member operations changed/);
      batch.tickets[0].source_commit = first;
      git(f.repo, 'config', 'remote.origin.pushurl', resolve(f.root, 'unknown.git'));
      assert.throws(() => reconcilePublished(options, { run: command }), /matching fetch and push URLs/);
      git(f.repo, 'config', '--unset', 'remote.origin.pushurl');
      const other = resolve(f.root, 'other');
      git(f.root, 'clone', f.remote, other);
      assert.throws(() => reconcilePublished({ ...options, project: other }, { run: command }), /missing or invalid/);
      const deniedPlan = (binary, args, extra) =>
        binary === 'bash' && args.includes('--verify-receipt')
          ? { status: 1, stderr: 'synthetic missing receipt' }
          : command(binary, args, extra);
      assert.throws(() => reconcilePublished(options, { run: deniedPlan }), /verify exact batch smoke receipt failed/);
      run(
        'git',
        [
          '-c',
          'user.name=Hot Sheet Test',
          '-c',
          'user.email=test@invalid.example',
          'commit',
          '--allow-empty',
          '-m',
          'independent main advance',
        ],
        other,
        f.env,
      );
      run('git', ['push', 'origin', 'main'], other, env);
      assert.throws(() => reconcilePublished(options, { run: command }), /Actual origin\/main does not equal/);
      assert.equal(readFileSync(seen, 'utf8'), 'push\npush\npush\n');
    } finally {
      f.dispose();
    }
  },
);

test(
  'HS2-GT57BQ staged pushes move only the integration branch and promotion fast-forwards main exactly',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      const env = withoutGitRepositoryEnv(f.env);
      gated(f, [], env);
      const main = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
      stagedPool(f, stagedLedger('ci', '0'.repeat(40)));
      run('git', ['switch', '-qc', 'integration'], f.repo, env);
      commit(f.repo, 'staged-1', env);
      const first = run('git', ['rev-parse', 'HEAD'], f.repo);
      run('bash', ['scripts/push.sh', '--staged', ...integrator, '--gate-arg', '--smoke'], f.repo, env);
      assert.equal(run('git', ['rev-parse', 'refs/heads/integration'], f.remote), first);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), main);
      // The hook verified the reservation instead of running the root gate a second time.
      assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\n');
      // A ci-staged integrator never pushes main directly unless its breaker tripped, even with a receipt.
      run('bash', ['scripts/check.sh'], f.repo, env);
      assert.throws(() => run('bash', ['scripts/push.sh', ...integrator], f.repo, env), /only through --promote/);
      // A rebuilt tip replaces the unpromoted old tip, never rewriting main.
      run('git', ['reset', '-q', '--hard', 'main'], f.repo, env);
      commit(f.repo, 'staged-2', env);
      const rebuilt = run('git', ['rev-parse', 'HEAD'], f.repo);
      run('bash', ['scripts/push.sh', '--staged', ...integrator, '--gate-arg', '--smoke'], f.repo, env);
      assert.equal(run('git', ['rev-parse', 'refs/heads/integration'], f.remote), rebuilt);
      // Promotion needs a green ledger batch for the exact SHA and runs no local gate.
      assert.throws(
        () => run('bash', ['scripts/push.sh', '--promote', rebuilt, ...integrator], f.repo, env),
        /No green/,
      );
      stagedPool(f, stagedLedger('green', rebuilt));
      run('git', ['switch', '-q', 'main'], f.repo, env);
      run('bash', ['scripts/push.sh', '--promote', rebuilt, ...integrator], f.repo, env);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), rebuilt);
      assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\ngate\ngate\n');
      // Replaying a completed promotion pushes nothing.
      run('bash', ['scripts/push.sh', '--promote', rebuilt, ...integrator], f.repo, env);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), rebuilt);
    } finally {
      f.dispose();
    }
  },
);

test('HS2-GT57BQ promotion is refused once main moved and no longer fast-forwards', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    const env = withoutGitRepositoryEnv(f.env);
    gated(f, [], env);
    run('git', ['switch', '-qc', 'integration'], f.repo, env);
    commit(f.repo, 'staged', env);
    const staged = run('git', ['rev-parse', 'HEAD'], f.repo);
    // Another writer moved main after the batch was staged.
    const writer = resolve(f.root, 'writer');
    run('git', ['clone', '-q', f.remote, writer], f.root, env);
    run('git', ['config', 'user.name', 'Remote Test'], writer);
    run('git', ['config', 'user.email', 'remote@invalid.example'], writer);
    commit(writer, 'moved', env);
    run('git', ['push', '-q', 'origin', 'main'], writer, env);
    const moved = run('git', ['rev-parse', 'refs/heads/main'], f.remote);
    stagedPool(f, stagedLedger('green', staged));
    assert.throws(
      () => run('bash', ['scripts/push.sh', '--promote', staged, ...integrator], f.repo, env),
      /no longer fast-forwards/,
    );
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), moved);
    // While the breaker is tripped, the integrator may integrate serially onto main.
    stagedPool(f, stagedLedger('green', staged, true));
    run('git', ['switch', '-q', 'main'], f.repo, env);
    run('git', ['pull', '-q', '--ff-only', 'origin', 'main'], f.repo, env);
    commit(f.repo, 'serial', env);
    gated(f, integrator, env);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), run('git', ['rev-parse', 'HEAD'], f.repo));
  } finally {
    f.dispose();
  }
});

const ownerRef = 'refs/hotsheet/integration-owner';
const publication = (repo, env, ...args) =>
  run('node', ['scripts/main-integration-window.mjs', 'publication', ...args], repo, env);
const remoteRef = (f, name) => run('git', ['rev-parse', name], f.remote, f.env);
const managed = (repo, env) => run('git', ['config', '--local', 'hotsheet.managedPublication', 'true'], repo, env);

function independentClone(f) {
  const other = resolve(f.root, 'independent');
  run('git', ['clone', '-q', f.remote, other], f.root, f.env);
  run('git', ['config', 'user.name', 'Second Synthetic Writer'], other, f.env);
  run('git', ['config', 'user.email', 'second@invalid.example'], other, f.env);
  run('git', ['config', 'core.hooksPath', '.githooks'], other, f.env);
  return other;
}

test('HS2-P0G8XN derives a different ticket epoch for each local code owner acquisition', ROOT_TEST_OPTIONS, () => {
  const repo = mkdtempSync(resolve(tmpdir(), 'hs2-p0g8xn-'));
  try {
    const env = withoutGitRepositoryEnv(process.env);
    const git = (args, input) => run('git', args, repo, env, input);
    git(['init', '-q', '-b', 'main']);
    git(['config', 'user.name', 'Synthetic Owner']);
    git(['config', 'user.email', 'owner@invalid.example']);
    const owner = '11111111-2222-4333-8444-555555555555';
    const first = '00000000-0000-0000-0000-000000000001';
    const next = 'ffffffff-ffff-ffff-ffff-ffffffffffff';
    const localOwner = git(['hash-object', '-w', '--stdin'], owner);
    const tree = git(['mktree'], '');
    const marker = (generation, publication, parents = [], identity = owner) =>
      git(
        ['commit-tree', tree, ...parents.flatMap((parent) => ['-p', parent])],
        JSON.stringify({ version: 1, generation, owner: identity, publication }),
      );
    const acquisition = marker(first, null);
    assert.throws(() => inspectCompletionEpochCandidate(repo, acquisition), /not enabled/);
    managed(repo, env);
    assert.throws(() => inspectCompletionEpochCandidate(repo, acquisition), /local managed owner/);
    git(['update-ref', 'refs/hotsheet/local-integration-owner', localOwner]);
    assert.deepEqual(inspectCompletionEpochCandidate(repo, acquisition), {
      owner,
      acquisition,
      predecessor: null,
      epoch: `${'0'.repeat(25)}1`,
    });
    const published = marker(next, { target: 'refs/heads/main', head: acquisition }, [acquisition]);
    assert.throws(() => inspectCompletionEpochCandidate(repo, published), /acquisition marker/);
    const reacquired = marker(next, null, [published]);
    assert.deepEqual(inspectCompletionEpochCandidate(repo, reacquired), {
      owner,
      acquisition: reacquired,
      predecessor: published,
      epoch: `7${'Z'.repeat(25)}`,
    });
    const unrelated = marker(next, null, [reacquired], '66666666-7777-4888-8999-000000000000');
    assert.throws(() => inspectCompletionEpochCandidate(repo, unrelated), /local managed owner/);
    const merge = marker(next, null, [published, acquisition]);
    assert.throws(() => inspectCompletionEpochCandidate(repo, merge), /zero or one predecessor/);
    assert.equal(git(['remote']), '');
    assert.equal(git(['for-each-ref', '--format=%(refname)']), 'refs/hotsheet/local-integration-owner');
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});

test(
  'HS2-P0G8XN retains the exact prepared acquisition for the existing guard without publishing',
  ROOT_TEST_OPTIONS,
  async () => {
    const root = mkdtempSync(resolve(tmpdir(), 'hs2-p0g8xn-prepare-'));
    try {
      const repo = resolve(root, 'code');
      const other = resolve(root, 'linked');
      mkdirSync(repo);
      const env = withoutGitRepositoryEnv(process.env);
      const git = (args, cwd = repo) => run('git', args, cwd, env);
      const first = '01M80000000000000000000000';
      const operation = '01M80000000000000000000001';
      const anchor = `refs/hotsheet/local-completion-acquisitions/${operation}`;
      const zero = '0'.repeat(40);
      git(['init', '-q', '-b', 'main']);
      git(['config', 'user.name', 'Synthetic Owner']);
      git(['config', 'user.email', 'owner@invalid.example']);
      git(['commit', '-q', '--allow-empty', '-m', 'Synthetic main']);
      const main = git(['rev-parse', 'HEAD']);
      assert.throws(() => prepareCompletionEpochCandidate(repo, first, null), /not enabled/);
      managed(repo, env);
      assert.throws(() => prepareCompletionEpochCandidate(repo, 'bad-id', null), /operation ULID/);
      assert.throws(() => prepareCompletionEpochCandidate(repo, first, main), /managed publication marker/);
      const predecessor = prepareCompletionEpochCandidate(repo, first, null).acquisition;
      git(['worktree', 'add', '-q', '--detach', other, main]);
      const worker = resolve(root, 'prepare.mjs');
      put(
        worker,
        [
          'const {prepareCompletionEpochCandidate} = await import(process.argv[2]);',
          'const [operation, predecessor] = process.argv.slice(3);',
          'console.log(JSON.stringify(prepareCompletionEpochCandidate(process.cwd(), operation, predecessor)));',
        ].join('\n'),
      );
      const args = [worker, resolve(source, 'scripts/main-integration-window.mjs'), operation, predecessor];
      const results = await Promise.all([repo, other].map((cwd) => runAsync('node', args, cwd, env).completed));
      for (const result of results) assert.equal(result.code, 0, result.output);
      const [prepared, recovered] = results.map(({ output }) => JSON.parse(output));
      assert.deepEqual(recovered, prepared);
      assert.deepEqual(prepareCompletionEpochCandidate(other, operation, predecessor.toUpperCase()), prepared);
      assert.equal(git(['rev-parse', anchor]), prepared.acquisition);
      assert.equal(git(['rev-parse', anchor], other), prepared.acquisition);
      assert.throws(() => prepareCompletionEpochCandidate(repo, operation, null), /another predecessor/);
      assert.equal(git(['rev-parse', anchor]), prepared.acquisition);
      const alias = '01M80000000000000000000002';
      const aliasRef = `refs/hotsheet/local-completion-acquisitions/${alias}`;
      git(['symbolic-ref', aliasRef, anchor]);
      assert.throws(
        () => prepareCompletionEpochCandidate(repo, alias, predecessor),
        /exact local completion acquisition ref/,
      );

      for (const path of [
        'scripts/main-integration-window.mjs',
        'scripts/main-integration-options.mjs',
        'scripts/integration-record.mjs',
        'scripts/ci-gate.mjs',
        'clients/web/scripts/repository-env.mjs',
        '.githooks/pre-push',
      ])
        put(resolve(repo, path), readFileSync(resolve(source, path)));
      const claimed = 'scripts/main-integration-window.mjs';
      const prepareCommand = (...input) => run('node', [claimed, 'publication', 'prepare', ...input], repo, env);
      assert.deepEqual(JSON.parse(prepareCommand(operation, predecessor)), prepared);
      assert.throws(() => prepareCommand(operation), /publication prepare/);
      const check = (previous) =>
        run('node', [claimed, 'verify-publication-claim', 'origin', previous, prepared.acquisition], repo, {
          ...env,
          HOTSHEET_PUBLICATION_CLAIM: `${previous}:${prepared.acquisition}`,
        });
      assert.equal(check(predecessor), '');
      assert.throws(() => check(zero), /does not match the managed publication action/);
      assert.throws(
        () =>
          run(
            'bash',
            ['.githooks/pre-push', 'reviewed-origin', 'changed-origin'],
            repo,
            {
              ...env,
              HOTSHEET_PAIRED_HANDOVER_ORIGIN: 'reviewed-origin',
            },
            `${prepared.acquisition} ${prepared.acquisition} refs/hotsheet/integration-owner ${predecessor}\n`,
          ),
        /one exact update on the reviewed origin/,
      );
      for (const [sourceRef, destination] of [
        [anchor, 'refs/hotsheet/integration-owner'],
        [prepared.acquisition, anchor],
      ]) {
        assert.throws(
          () =>
            run(
              'bash',
              ['.githooks/pre-push', 'origin', 'synthetic-unused'],
              repo,
              env,
              `${sourceRef} ${prepared.acquisition} ${destination} ${zero}\n`,
            ),
          /prepared completion acquisition ref stays local/,
        );
      }

      assert.equal(git(['remote']), '');
      assert.equal(git(['rev-parse', 'refs/heads/main']), main);
      assert.equal(git(['for-each-ref', '--format=%(refname)', 'refs/hotsheet/integration-owner']), '');
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  },
);

test(
  'HS2-556ABR refuses managed acquisition and hook proofs with common Git history metadata',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      managed(f.repo, f.env);
      const git = (args, cwd = f.repo) => run('git', args, cwd, f.env);
      const first = '01M80000000000000000000000';
      const next = '01M80000000000000000000001';
      const zero = '0'.repeat(40);
      const prepared = prepareCompletionEpochCandidate(f.repo, first, null);
      const linked = resolve(f.root, 'linked-owner');
      git(['worktree', 'add', '-q', '--detach', linked, 'HEAD']);
      const common = git(['rev-parse', '--path-format=absolute', '--git-common-dir'], linked);
      const refs = () => git(['for-each-ref', '--format=%(refname) %(objectname)']);
      const before = refs();
      const hook = () =>
        run(
          'node',
          ['scripts/main-integration-window.mjs', 'verify-publication-claim', 'origin', zero, prepared.acquisition],
          f.repo,
          { ...f.env, HOTSHEET_PUBLICATION_CLAIM: `${zero}:${prepared.acquisition}` },
        );
      assert.equal(hook(), '');
      for (const metadata of ['info/grafts', 'shallow']) {
        const path = resolve(common, metadata);
        put(path, '');
        assert.throws(
          () => prepareCompletionEpochCandidate(linked, next, prepared.acquisition),
          /requires accessible history/,
        );
        assert.throws(hook, /requires accessible history/);
        assert.equal(refs(), before);
        rmSync(path);
      }
      assert.equal(hook(), '');
    } finally {
      f.dispose();
    }
  },
);

test(
  'HS2-RZ7DB9 guarded main pairs one immutable intent and reuses it after a rejected code push',
  ROOT_TEST_OPTIONS,
  async () => {
    const f = fixture();
    try {
      gated(f);
      const base = remoteRef(f, 'refs/heads/main');
      const store = resolve(f.root, 'tickets');
      const ticketRemote = resolve(f.root, 'tickets.git');
      const native = '01M80000000000000000000000';
      const storeInstance = '01M80000000000000000000001';
      const operation = '01M80000000000000000000002';
      const qualified = `local:${native}`;
      const ticketBranch = 'refs/heads/tickets';
      const intentRef = `refs/hotsheet/completion-intents/${operation}`;
      const claimRef = `refs/hotsheet/claims/${native}`;
      const readTicketRef = (ref) => run('git', ['for-each-ref', '--format=%(objectname)', ref], ticketRemote, f.env);
      mkdirSync(store);
      run('git', ['init', '-b', 'tickets'], store, f.env);
      run('git', ['config', 'user.name', 'Synthetic Ticket Owner'], store, f.env);
      run('git', ['config', 'user.email', 'owner@invalid.example'], store, f.env);
      put(
        resolve(store, 'hotsheet-store.json'),
        JSON.stringify({ instanceId: storeInstance, managedCompletion: 'cooperativeGit' }),
      );
      put(resolve(store, 'tickets/00', `${native}.md`), 'Synthetic ticket\n');
      run('git', ['add', 'hotsheet-store.json', `tickets/00/${native}.md`], store, f.env);
      run('git', ['commit', '-m', 'Synthetic ticket and policy'], store, f.env);
      run('git', ['init', '--bare', '-b', 'tickets', ticketRemote], f.root, f.env);
      run('git', ['remote', 'add', 'origin', ticketRemote], store, f.env);
      run('git', ['push', 'origin', ticketBranch], store, f.env);
      const ticketHead = readTicketRef(ticketBranch);
      run('git', ['update-ref', claimRef, ticketHead], ticketRemote, f.env);

      commit(f.repo, 'reviewed-code', f.env);
      const codeHead = run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
      const record = {
        version: 1,
        operation,
        ticket: `@project/${qualified}`,
        storeInstance,
        ticketBranch,
        codeRepository: 'github.com:123456',
        codeHead,
        source: [codeHead],
      };
      const reviewedFile = resolve(f.root, 'reviewed.json');
      put(reviewedFile, JSON.stringify(record));
      const provider = { provider: 'git', connection_id: 'local', locator: store };
      const checkout = {
        id: 'project',
        root: f.repo,
        sources: [provider],
        store_instance_ids: { local: storeInstance },
      };
      const cli = resolve(f.root, 'bin/hotsheet-cli');
      put(
        cli,
        [
          '#!/bin/sh',
          '[ "$HOTSHEET_NATIVE_SECRETS" = deny ] || exit 1',
          'case "$1:$2:$3" in',
          '  checkout:resolve:project) printf "%s" "$HS2_TEST_CHECKOUT"; exit ;;',
          '  edit:"$HS2_TEST_NATIVE":-C) [ "$4" = "$HS2_TEST_STORE" ] && [ "$5" = "--started-phase" ]; exit ;;',
          'esac',
          '[ "$1" = "-C" ] && [ "$2" = "$HS2_TEST_STORE" ] || exit 1',
          'case "$3" in',
          '  providers) printf "%s" "$HS2_TEST_PROVIDER" ;;',
          '  provider-get) [ "$4" = local ] && [ "$5" = "$HS2_TEST_NATIVE" ] || exit 1; printf "%s" "$HS2_TEST_TICKET" ;;',
          '  *) exit 1 ;;',
          'esac',
          '',
        ].join('\n'),
        true,
      );
      const env = {
        ...f.env,
        HOTSHEET_MAIN_WINDOW_CLI: cli,
        HS2_TEST_STORE: store,
        HS2_TEST_NATIVE: native,
        HS2_TEST_CHECKOUT: JSON.stringify(checkout),
        HS2_TEST_PROVIDER: JSON.stringify([provider]),
        HS2_TEST_TICKET: JSON.stringify({ connection_id: 'local', native_id: native, qualified_id: qualified }),
      };
      const args = [
        '--standalone',
        '--source-store',
        store,
        '--completion-intent',
        reviewedFile,
        '--gate-arg',
        '--ticket',
        '--gate-arg',
        qualified,
      ];
      assert.throws(() => gated(f, args, env), /requires managed publication/);
      assert.equal(readTicketRef(intentRef), '');
      managed(f.repo, env);
      publication(f.repo, env, 'claim', 'unowned');
      const owner = remoteRef(f, ownerRef);
      assert.throws(
        () =>
          gated(f, args, {
            ...env,
            HS2_TEST_CHECKOUT: JSON.stringify({ ...checkout, unverified_store_sources: { local: store } }),
          }),
        /reviewed local Git checkout and store/,
      );
      assert.equal(readTicketRef(intentRef), '');

      const reject = resolve(f.remote, 'hooks/pre-receive');
      put(reject, '#!/bin/sh\necho synthetic-code-receive-rejected >&2\nexit 1\n', true);
      assert.throws(() => gated(f, args, env), /synthetic-code-receive-rejected/);
      const intent = readTicketRef(intentRef);
      assert.match(intent, /^[0-9a-f]{40}$/);
      assert.deepEqual(JSON.parse(run('git', ['show', '-s', '--format=%B', intent], ticketRemote, env)), record);
      assert.equal(readTicketRef(ticketBranch), ticketHead);
      assert.equal(readTicketRef(claimRef), ticketHead);
      assert.equal(remoteRef(f, 'refs/heads/main'), base);
      assert.equal(remoteRef(f, ownerRef), owner);

      rmSync(reject);
      put(reviewedFile, JSON.stringify({ ...record, source: [base] }));
      assert.throws(() => gated(f, args, env), /different immutable ticket completion intent/);
      assert.equal(readTicketRef(intentRef), intent);
      assert.equal(remoteRef(f, ownerRef), owner);

      put(reviewedFile, JSON.stringify(record));
      const intentTree = run('git', ['show', '-s', '--format=%T', intent], store, env);
      const localIntent = run(
        'git',
        ['commit-tree', intentTree, '-m', JSON.stringify({ ...record, source: [base] })],
        store,
        env,
      );
      // A conflicting local view of the same OID does not change the canonical intent.
      run('git', ['replace', intent, localIntent], store, env);
      assert.equal(gated(f, args, env), `Confirmed remote main contains ${codeHead}`);
      assert.equal(readTicketRef(intentRef), intent);
      assert.equal(readTicketRef(ticketBranch), ticketHead);
      assert.equal(readTicketRef(claimRef), ticketHead);
      assert.equal(remoteRef(f, 'refs/heads/main'), codeHead);
      const marker = remoteRef(f, ownerRef);
      assert.notEqual(marker, owner);
      const status = JSON.parse(publication(f.repo, env, 'status'));
      assert.deepEqual(status.marker.publication.completionIntent, {
        intent,
        operation,
        ticket: record.ticket,
        source: [codeHead],
      });
      const corroborated = await inspectCompletionPublication(f.repo, marker, record.ticket, {
        ticketRepository: store,
        ticketRemote: 'origin',
        ticketBranch,
        localTicket: record.ticket,
        storeInstance,
        codeRepository: record.codeRepository,
      });
      assert.equal(corroborated.intent, intent);
      assert.throws(() => gated(f, args, env), /already on origin main/);
      assert.equal(remoteRef(f, ownerRef), marker);
    } finally {
      f.dispose();
    }
  },
);

test('HS2-RZ7DB9 reads an optional exact completion intent from a fetched code marker', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    gated(f);
    const other = independentClone(f);
    for (const repo of [f.repo, other]) managed(repo, f.env);
    publication(f.repo, f.env, 'claim', 'unowned');
    const legacy = JSON.parse(publication(other, f.env, 'status'));
    assert.equal(legacy.marker.publication, null);
    const original = legacy.refs[ownerRef];
    const head = remoteRef(f, 'refs/heads/main');
    const emptyTree = run('git', ['show', '-s', '--format=%T', original], f.repo, f.env);
    const appendFixtureMarker = (next, previous) => {
      const marker = run('git', ['commit-tree', emptyTree, '-p', previous, '-m', JSON.stringify(next)], f.repo, f.env);
      run('git', ['fetch', '--no-tags', f.repo, marker], f.remote, f.env);
      run('git', ['update-ref', ownerRef, marker, previous], f.remote, f.env);
      return marker;
    };
    const bound = {
      ...legacy.marker,
      publication: {
        target: 'refs/heads/main',
        head,
        completionIntent: {
          intent: 'a'.repeat(40),
          operation: '01ARZ3NDEKTSV4RRFFQ69G5FB0',
          ticket: '@project-a/connection-a:01ARZ3NDEKTSV4RRFFQ69G5FB1',
          source: [head],
        },
      },
    };
    const actual = appendFixtureMarker(bound, original);
    const read = JSON.parse(publication(other, f.env, 'status'));
    assert.equal(read.refs[ownerRef], actual);
    assert.deepEqual(read.marker, bound);
    appendFixtureMarker({ ...bound, publication: { ...bound.publication, target: 'refs/heads/integration' } }, actual);
    assert.throws(() => publication(other, f.env, 'status'), /Invalid managed completion publication intent/);
    assert.equal(remoteRef(f, 'refs/heads/main'), head);
  } finally {
    f.dispose();
  }
});

test(
  'HS2-RZ7DB9 recovers the paired intent from two reviewed remotes after code owner handover',
  ROOT_TEST_OPTIONS,
  async () => {
    const f = fixture();
    try {
      gated(f);
      managed(f.repo, f.env);
      publication(f.repo, f.env, 'claim', 'unowned');
      const previous = JSON.parse(publication(f.repo, f.env, 'status'));
      const before = previous.refs['refs/heads/main'];
      const previousOwner = previous.refs[ownerRef];
      commit(f.repo, 'reviewed-code', f.env);
      const head = run('git', ['rev-parse', 'HEAD'], f.repo, f.env);

      const ticketRemote = resolve(f.root, 'ticket.git');
      const ticketWriter = resolve(f.root, 'ticket-writer');
      const ticketReader = resolve(f.root, 'ticket-reader');
      run('git', ['init', '-q', '--bare', '-b', 'tickets', ticketRemote], f.root, f.env);
      run('git', ['init', '-q', '-b', 'tickets', ticketWriter], f.root, f.env);
      run('git', ['config', 'user.name', 'Synthetic Ticket Owner'], ticketWriter, f.env);
      run('git', ['config', 'user.email', 'ticket@invalid.example'], ticketWriter, f.env);
      run('git', ['remote', 'add', 'origin', ticketRemote], ticketWriter, f.env);
      const ticketBranch = 'refs/heads/tickets';
      const storeInstance = '01ARZ3NDEKTSV4RRFFQ69G5FA1';
      const operation = '01ARZ3NDEKTSV4RRFFQ69G5FB0';
      const native = '01ARZ3NDEKTSV4RRFFQ69G5FB1';
      const initiatingTicket = `@first-project/first-connection:${native}`;
      const selected = `@second-project/second-connection:${native}`;
      const codeRepository = 'github.com:4912';
      const ticketPath = `tickets/${native.slice(-2)}/${native}.md`;
      put(
        resolve(ticketWriter, 'hotsheet-store.json'),
        JSON.stringify({ instanceId: storeInstance, managedCompletion: 'cooperativeGit' }),
      );
      put(resolve(ticketWriter, ticketPath), 'Synthetic ticket\n');
      run('git', ['add', '--', 'hotsheet-store.json', ticketPath], ticketWriter, f.env);
      run('git', ['commit', '-qm', 'Synthetic managed ticket branch'], ticketWriter, f.env);
      const ticketHead = run('git', ['rev-parse', 'HEAD'], ticketWriter, f.env);
      const emptyTicketTree = run('git', ['mktree'], ticketWriter, f.env, '');
      const intentRef = `refs/hotsheet/completion-intents/${operation}`;
      const intentRecord = {
        version: 1,
        operation,
        ticket: initiatingTicket,
        storeInstance,
        ticketBranch,
        codeRepository,
        codeHead: head,
        source: [head],
      };
      const intent = run(
        'git',
        ['commit-tree', emptyTicketTree, '-m', JSON.stringify(intentRecord)],
        ticketWriter,
        f.env,
      );
      run(
        'git',
        ['push', '--atomic', 'origin', `HEAD:${ticketBranch}`, 'HEAD:refs/heads/another', `${intent}:${intentRef}`],
        ticketWriter,
        f.env,
      );
      run('git', ['clone', '-q', '--no-local', ticketRemote, ticketReader], f.root, f.env);

      const markerRecord = {
        ...previous.marker,
        publication: {
          target: 'refs/heads/main',
          head,
          completionIntent: { intent, operation, ticket: initiatingTicket, source: [head] },
        },
      };
      const emptyCodeTree = run('git', ['show', '-s', '--format=%T', previousOwner], f.repo, f.env);
      const marker = run(
        'git',
        ['commit-tree', emptyCodeTree, '-p', previousOwner, '-m', JSON.stringify(markerRecord)],
        f.repo,
        f.env,
      );
      run('git', ['fetch', '--no-tags', f.repo, head, marker], f.remote, f.env);
      // Seed the paired main and owner update on the disposable remote in one Git transaction.
      run(
        'git',
        ['update-ref', '--stdin'],
        f.remote,
        f.env,
        `start\nupdate refs/heads/main ${head} ${before}\nupdate ${ownerRef} ${marker} ${previousOwner}\nprepare\ncommit\n`,
      );

      const other = independentClone(f);
      managed(other, f.env);
      publication(other, f.env, 'claim', marker);
      const successor = remoteRef(f, ownerRef);
      assert.notEqual(successor, marker);
      const reviewed = {
        ticketRepository: ticketReader,
        ticketRemote: 'origin',
        ticketBranch,
        localTicket: selected,
        storeInstance,
        codeRepository,
      };
      const recovered = await inspectCompletionPublication(other, marker, selected, reviewed);
      assert.equal(recovered.intent, intent);
      assert.equal(recovered.codeMarker, marker);
      assert.equal(recovered.ticketHead, ticketHead);
      assert.equal(recovered.mapping.ticket.project_id, 'first-project');
      assert.equal(recovered.mapping.ticket.native_id, native);

      const localOwner = run('git', ['commit-tree', emptyCodeTree, '-m', 'Local-only owner view'], other, f.env);
      run('git', ['replace', successor, localOwner], other, f.env);
      assert.deepEqual(await inspectCompletionPublication(other, marker, selected, reviewed), recovered);
      run('git', ['replace', '-d', successor], other, f.env);

      const gateReply = {
        id: 747,
        repository: { id: 4912 },
        run_attempt: 2,
        name: 'CI',
        path: '.github/workflows/ci.yml',
        event: 'push',
        head_branch: 'main',
        head_sha: head,
        status: 'completed',
        conclusion: 'success',
        created_at: '2026-12-01T10:00:00Z',
      };
      const verify = (reply) =>
        verifySerialCompletionPublication({
          repo: other,
          marker,
          selected,
          reviewed: { ...reviewed, codeSlug: 'synthetic-owner/synthetic-repo' },
          runId: 747,
          run(binary, args, options) {
            if (binary === 'git') {
              assert.equal(args[0], '--no-replace-objects');
              return spawnSync(binary, args, { ...options, env: f.env, encoding: 'utf8' });
            }
            assert.deepEqual(
              [binary, ...args],
              [
                'gh',
                'api',
                '--method',
                'GET',
                '--hostname',
                'github.com',
                'repos/synthetic-owner/synthetic-repo/actions/runs/747',
              ],
            );
            return { status: 0, stdout: JSON.stringify(reply) };
          },
        });
      assert.deepEqual(await verify(gateReply), {
        version: 1,
        operation,
        ticket: native,
        storeInstance,
        ticketBranch,
        ticketBase: ticketHead,
        codeRepository,
        codeMarker: marker,
        codeHead: head,
        intent,
        gate: { runId: 747, attempt: 2, head },
      });
      await assert.rejects(verify({ ...gateReply, conclusion: 'failure' }), /does not cover the publication/);
      await assert.rejects(verify({ ...gateReply, repository: { id: 4913 } }), /different owning repository identity/);
      run('git', ['config', '--local', 'hotsheet.managedPublication', 'false'], other, f.env);
      await assert.rejects(verify(gateReply), /not enabled in the reviewed code clone/);
      managed(other, f.env);

      await assert.rejects(
        inspectCompletionPublication(other, marker, initiatingTicket, reviewed),
        /reviewed local Git binding/,
      );
      await assert.rejects(
        inspectCompletionPublication(other, marker, selected, { ...reviewed, storeInstance: operation }),
        /reviewed local Git binding/,
      );
      for (const mismatch of [{ codeRepository: 'github.com:9012' }, { ticketBranch: 'refs/heads/another' }])
        await assert.rejects(
          inspectCompletionPublication(other, marker, selected, { ...reviewed, ...mismatch }),
          /intent does not match/,
        );
      await assert.rejects(
        inspectCompletionPublication(other, head, selected, reviewed),
        /outside current code owner history/,
      );
      run('git', ['update-ref', intentRef, ticketHead, intent], ticketRemote, f.env);
      await assert.rejects(
        inspectCompletionPublication(other, marker, selected, reviewed),
        /exact completion intent is missing/,
      );
      run('git', ['update-ref', '-d', intentRef, ticketHead], ticketRemote, f.env);
      await assert.rejects(
        inspectCompletionPublication(other, marker, selected, reviewed),
        /exact completion intent is missing/,
      );
      assert.equal(remoteRef(f, ownerRef), successor);
      assert.equal(remoteRef(f, 'refs/heads/main'), head);
      assert.equal(run('git', ['rev-parse', ticketBranch], ticketRemote, f.env), ticketHead);
    } finally {
      f.dispose();
    }
  },
);

test(
  'HS2-ZGW4XK carries the acquisition through long guarded owner history and same-clone reacquisition',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      gated(f);
      managed(f.repo, f.env);
      publication(f.repo, f.env, 'claim', 'unowned');
      const snapshot = () => JSON.parse(publication(f.repo, f.env, 'status'));
      const initial = snapshot();
      const acquired = initial.refs[ownerRef];
      const target = 'refs/heads/main';
      const head = initial.refs[target];
      assert.equal(initial.marker.publication, null);
      const { owner } = initial.marker;
      const emptyTree = run('git', ['show', '-s', '--format=%T', acquired], f.remote, f.env);
      const appendFixtureMarker = (parent, generation, published) => {
        const marker = {
          version: 1,
          owner,
          generation: `11111111-2222-4333-8444-${String(generation).padStart(12, '0')}`,
          publication: published,
        };
        return run(
          'git',
          [
            '-c',
            'user.name=Synthetic Owner',
            '-c',
            'user.email=owner@invalid.example',
            'commit-tree',
            emptyTree,
            '-p',
            parent,
            '-m',
            JSON.stringify(marker),
          ],
          f.remote,
          f.env,
        );
      };
      const replaceFixtureTip = (next, previous) =>
        run('git', ['update-ref', ownerRef, next, previous], f.remote, f.env);
      const legacy = appendFixtureMarker(acquired, 1, { target, head });
      replaceFixtureTip(legacy, acquired);
      assert.deepEqual(snapshot().marker.publication, { target, head });

      commit(f.repo, 'adopt-acquisition', f.env);
      gated(f);
      const adopted = snapshot();
      assert.equal(adopted.marker.publication.acquisition, acquired);
      assert.equal(run('git', ['show', '-s', '--format=%P', adopted.refs[ownerRef]], f.remote, f.env), legacy);
      let longTip = adopted.refs[ownerRef];
      // Populate history cheaply, then exercise the real guarded ref transaction.
      for (let generation = 2; generation <= 68; generation++) {
        longTip = appendFixtureMarker(longTip, generation, adopted.marker.publication);
      }
      replaceFixtureTip(longTip, adopted.refs[ownerRef]);
      commit(f.repo, 'long-lived-owner', f.env);
      gated(f);
      const continued = snapshot();
      assert.equal(continued.marker.publication.acquisition, acquired);
      assert.equal(run('git', ['show', '-s', '--format=%P', continued.refs[ownerRef]], f.remote, f.env), longTip);
      assert.equal(continued.refs[target], run('git', ['rev-parse', 'HEAD'], f.repo, f.env));

      publication(f.repo, f.env, 'claim', continued.refs[ownerRef]);
      const resumed = snapshot();
      const reacquired = resumed.refs[ownerRef];
      assert.notEqual(reacquired, acquired);
      assert.equal(resumed.marker.owner, owner);
      assert.equal(resumed.marker.publication, null);
      const badPointer = appendFixtureMarker(reacquired, 69, continued.marker.publication);
      replaceFixtureTip(badPointer, reacquired);
      commit(f.repo, 'reacquired-owner', f.env);
      assert.throws(() => gated(f), /acquisition does not match its predecessor/);
      assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, target)], [badPointer, continued.refs[target]]);

      const malformed = appendFixtureMarker(reacquired, 70, { ...continued.marker.publication, acquisition: null });
      replaceFixtureTip(malformed, badPointer);
      assert.throws(() => snapshot(), /invalid managed publication acquisition/);
      assert.equal(remoteRef(f, target), continued.refs[target]);
      replaceFixtureTip(reacquired, malformed);

      // A replacement object in the publisher clone cannot redefine either marker.
      run('git', ['replace', reacquired, acquired], f.repo, f.env);
      gated(f);
      const final = snapshot();
      assert.deepEqual(final.marker.publication, { target, head: final.refs[target], acquisition: reacquired });
      assert.notEqual(final.refs[target], continued.refs[target]);
    } finally {
      f.dispose();
    }
  },
);

test('HS2-BZ36JS only one independent clone can claim an empty managed owner ref', { timeout: 60_000 }, async () => {
  const f = fixture();
  try {
    gated(f);
    const other = independentClone(f);
    for (const repo of [f.repo, other]) managed(repo, f.env);
    const contenders = [f.repo, other].map((repo) =>
      runAsync('node', ['scripts/main-integration-window.mjs', 'publication', 'claim', 'unowned'], repo, f.env),
    );
    const results = await Promise.all(contenders.map((child) => child.completed));
    assert.equal(results.filter(({ code }) => code === 0).length, 1, JSON.stringify(results));
    const winner = results[0].code === 0 ? f.repo : other;
    const status = JSON.parse(publication(winner, f.env, 'status'));
    assert.equal(status.refs[ownerRef], remoteRef(f, ownerRef));
    assert.equal(status.marker.owner, status.localOwner);
    assert.equal(status.marker.publication, null);
  } finally {
    f.dispose();
  }
});

test(
  'HS2-BZ36JS an explicit takeover fences a prior owner during a green local gate',
  { timeout: 90_000 },
  async () => {
    const f = fixture();
    const hold = resolve(f.root, 'managed-hold');
    let oldWriter;
    try {
      gated(f);
      const other = independentClone(f);
      const base = remoteRef(f, 'refs/heads/main');
      for (const repo of [f.repo, other]) managed(repo, f.env);
      publication(f.repo, f.env, 'claim', 'unowned');
      const before = remoteRef(f, ownerRef);
      commit(f.repo, 'old-writer', f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      put(hold, 'hold');
      oldWriter = runAsync('bash', ['scripts/push.sh'], f.repo, { ...f.env, HS2_TEST_HOLD: hold });
      await waitForFile(f.env.HS2_TEST_STARTED, oldWriter);
      publication(other, f.env, 'claim', before);
      const takeover = remoteRef(f, ownerRef);
      assert.notEqual(takeover, before);
      rmSync(hold);
      const rejected = await oldWriter.completed;
      assert.notEqual(rejected.code, 0, rejected.output);
      assert.match(rejected.output, /does not own managed publication/);
      assert.equal(remoteRef(f, 'refs/heads/main'), base);
      assert.equal(remoteRef(f, ownerRef), takeover);
      assert.throws(() => publication(f.repo, f.env, 'claim', before), /marker changed/);
      commit(other, 'new-writer', f.env);
      const head = run('git', ['rev-parse', 'HEAD'], other, f.env);
      gated(f, [], f.env, other);
      const status = JSON.parse(publication(other, f.env, 'status'));
      assert.notEqual(status.refs[ownerRef], takeover);
      assert.equal(status.refs['refs/heads/main'], head);
      assert.deepEqual(status.marker.publication, { target: 'refs/heads/main', head, acquisition: takeover });
      // Exact local gates are still enforced in managed mode.
      commit(other, 'not-gated', f.env);
      assert.throws(() => run('bash', ['scripts/push.sh'], other, f.env), /gate.+(pass|receipt)/s);
      assert.equal(remoteRef(f, ownerRef), status.refs[ownerRef]);
    } finally {
      rmSync(hold, { force: true });
      if (oldWriter) await oldWriter.completed;
      f.dispose();
    }
  },
);

test(
  'HS2-BZ36JS Git fences a takeover at transport and a crashed writer can be recovered',
  { timeout: 90_000 },
  async () => {
    const f = fixture();
    const hold = resolve(f.root, 'hold-final-push');
    const firstStarted = f.env.HS2_TEST_STARTED;
    const publisher = (repo) =>
      runAsync('bash', ['scripts/push.sh'], repo, { ...f.env, HS2_TEST_MANAGED_PUSH_HOLD: hold });
    let running;
    try {
      gated(f);
      const base = remoteRef(f, 'refs/heads/main');
      const other = independentClone(f);
      for (const repo of [f.repo, other]) managed(repo, f.env);
      put(
        resolve(f.remote, 'hooks/pre-receive'),
        `#!/bin/sh
if [ -n "$HS2_TEST_MANAGED_PUSH_HOLD" ]; then
  while read -r old next ref; do
    if [ "$ref" = refs/heads/main ]; then
      echo "$$" > "$HS2_TEST_STARTED"
      while [ -f "$HS2_TEST_MANAGED_PUSH_HOLD" ]; do sleep 0.1; done
    fi
  done
fi
`,
        true,
      );
      publication(f.repo, f.env, 'claim', 'unowned');
      const first = remoteRef(f, ownerRef);
      commit(f.repo, 'recoverable-work', f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      put(hold, 'hold');
      running = publisher(f.repo);
      await waitForFile(firstStarted, running);
      // The local window has already verified the paired args. Only the exact
      // remote Git lease can stop this otherwise fast-forwarding code update.
      publication(other, f.env, 'claim', first);
      const replacement = remoteRef(f, ownerRef);
      rmSync(hold);
      const rejected = await running.completed;
      assert.notEqual(rejected.code, 0, rejected.output);
      assert.match(rejected.output, /cannot lock ref ['"]?refs\/hotsheet\/integration-owner|atomic transaction failed/);
      assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, 'refs/heads/main')], [replacement, base]);

      rmSync(firstStarted);
      commit(other, 'crashed-work', f.env);
      run('bash', ['scripts/check.sh'], other, f.env);
      put(hold, 'hold');
      running = publisher(other);
      await waitForFile(firstStarted, running);
      const receiveHookPid = Number(readFileSync(firstStarted, 'utf8'));
      assert.ok(receiveHookPid > 0);
      process.kill(-running.child.pid, 'SIGKILL');
      process.kill(receiveHookPid, 'SIGKILL');
      assert.notEqual((await running.completed).code, 0);
      assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, 'refs/heads/main')], [replacement, base]);
      rmSync(hold);
      // Taking over an abandoned remote marker does not need the dead clone's
      // local window, its clock, or a redundant write to main.
      publication(f.repo, f.env, 'claim', replacement);
      const recovered = remoteRef(f, ownerRef);
      assert.notEqual(recovered, replacement);
      gated(f);
      assert.notEqual(remoteRef(f, ownerRef), recovered);
      assert.equal(remoteRef(f, 'refs/heads/main'), run('git', ['rev-parse', 'HEAD'], f.repo, f.env));
    } finally {
      rmSync(hold, { force: true });
      if (running) await running.completed;
      f.dispose();
    }
  },
);

test(
  'HS2-BZ36JS managed staging and promotion pair exact ref updates and reject stale green SHA',
  ROOT_TEST_OPTIONS,
  () => {
    const f = fixture();
    try {
      gated(f);
      managed(f.repo, f.env);
      publication(f.repo, f.env, 'claim', 'unowned');
      const original = remoteRef(f, ownerRef);
      const main = remoteRef(f, 'refs/heads/main');
      stagedPool(f, stagedLedger('ci', main));
      run('git', ['switch', '-qc', 'integration'], f.repo, f.env);
      commit(f.repo, 'stage-one', f.env);
      const first = run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
      const stage = () =>
        run('bash', ['scripts/push.sh', '--staged', ...integrator, '--gate-arg', '--smoke'], f.repo, f.env);
      const promote = (head) => run('bash', ['scripts/push.sh', '--promote', head, ...integrator], f.repo, f.env);
      assert.throws(
        () => run('git', ['push', 'origin', 'HEAD:integration'], f.repo, f.env),
        /paired origin owner marker/,
      );
      stage();
      const firstMarker = remoteRef(f, ownerRef);
      assert.notEqual(firstMarker, original);
      assert.equal(remoteRef(f, 'refs/heads/integration'), first);
      assert.equal(remoteRef(f, 'refs/heads/main'), main);
      assert.throws(() => promote(first), /No green staged batch/);
      assert.throws(() => run('git', ['push', 'origin', ':integration'], f.repo, f.env), /paired origin owner marker/);

      // Rebuilding an unpromoted staging tip still works, with its exact lease.
      run('git', ['reset', '-q', '--hard', main], f.repo, f.env);
      commit(f.repo, 'stage-two', f.env);
      const second = run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
      stage();
      const secondMarker = remoteRef(f, ownerRef);
      assert.notEqual(secondMarker, firstMarker);
      assert.equal(remoteRef(f, 'refs/heads/integration'), second);
      stagedPool(f, stagedLedger('green', first));
      assert.throws(() => promote(first), /exact green SHA to remain on origin integration/);
      assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, 'refs/heads/main')], [secondMarker, main]);
      stagedPool(f, stagedLedger('green', second));
      // CI can be green while the remote still rejects the compound update.
      const hook = resolve(f.remote, 'hooks/update');
      put(
        hook,
        `#!/bin/sh
[ "$1" != refs/heads/main ]
`,
        true,
      );
      assert.throws(() => promote(second), /hook declined|failed/);
      assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, 'refs/heads/main')], [secondMarker, main]);
      rmSync(hook);
      promote(second);
      const status = JSON.parse(publication(f.repo, f.env, 'status'));
      assert.equal(status.refs['refs/heads/main'], second);
      assert.deepEqual(status.marker.publication, { target: 'refs/heads/main', head: second, acquisition: original });
      promote(second);
      assert.equal(remoteRef(f, ownerRef), status.refs[ownerRef]);
    } finally {
      f.dispose();
    }
  },
);

test('HS2-BZ36JS unavailable atomic support still allows local edits and handoffs', ROOT_TEST_OPTIONS, () => {
  const f = fixture();
  try {
    gated(f);
    managed(f.repo, f.env);
    const base = remoteRef(f, 'refs/heads/main');
    const target = () => run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
    run('git', ['config', 'receive.advertiseAtomic', 'false'], f.remote, f.env);
    assert.throws(() => publication(f.repo, f.env, 'claim', 'unowned'), /atomic push/);
    assert.throws(() => remoteRef(f, ownerRef));
    run('git', ['config', 'receive.advertiseAtomic', 'true'], f.remote, f.env);
    publication(f.repo, f.env, 'claim', 'unowned');
    const owner = remoteRef(f, ownerRef);
    commit(f.repo, '.hotsheet2/groups/synthetic.json', f.env);
    // The automatic registry exemption must not publish the protected ref.
    assert.throws(() => run('git', ['push', 'origin', 'main'], f.repo, f.env), /paired origin owner marker/);
    assert.throws(() => run('git', ['push', f.remote, 'main'], f.repo, f.env), /paired origin owner marker/);
    run('git', ['push', 'origin', 'HEAD:refs/heads/merge-pending/HS2-SYNTHETIC'], f.repo, f.env);
    assert.equal(remoteRef(f, 'refs/heads/merge-pending/HS2-SYNTHETIC'), target());
    run('git', ['config', 'receive.advertiseAtomic', 'false'], f.remote, f.env);
    assert.throws(() => gated(f), /atomic push/);
    assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, 'refs/heads/main')], [owner, base]);
    run('git', ['remote', 'set-url', 'origin', resolve(f.root, 'offline.git')], f.repo, f.env);
    const beforeOffline = target();
    commit(f.repo, 'offline-change', f.env);
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    assert.notEqual(target(), beforeOffline);
    assert.throws(() => run('bash', ['scripts/push.sh'], f.repo, f.env), /ls-remote failed/);
    assert.deepEqual([remoteRef(f, ownerRef), remoteRef(f, 'refs/heads/main')], [owner, base]);
  } finally {
    f.dispose();
  }
});

test(
  'HS2-QP2AM2 a stalled Git launch is transient and the heartbeat skips it while the lease lasts',
  ROOT_TEST_OPTIONS,
  () => {
    // A launch that times out or is killed twice is a transient error that names the likely host stall.
    for (const stalled of [
      { error: Object.assign(new Error('spawnSync git ETIMEDOUT'), { code: 'ETIMEDOUT' }), status: null },
      { signal: 'SIGKILL', status: null },
    ]) {
      let reads = 0;
      assert.throws(
        () =>
          readWindow('/nonexistent-synthetic-repo', () => {
            reads++;
            return { stdout: '', stderr: '', ...stalled };
          }),
        (error) =>
          error instanceof TransientGitError &&
          /Cannot read main integration ref: git rev-parse/.test(error.message) &&
          /syspolicyd/.test(error.message),
      );
      assert.equal(reads, 2, 'one retry before reporting');
    }
    // A Git failure that ran to completion is not transient.
    assert.throws(
      () => readWindow('/nonexistent-synthetic-repo', () => ({ status: 128, stderr: 'fatal: synthetic' })),
      (error) => !(error instanceof TransientGitError),
    );

    const now = 1_000_000;
    const transient = new TransientGitError('git rev-parse did not finish within 10 s');
    // The last renewal outlasts another tick: skip this one.
    assert.equal(heartbeatTolerates(transient, now + 100_000, now, 20_000), true);
    // It could lapse before the next tick, or already has: stop.
    assert.equal(heartbeatTolerates(transient, now + 20_000, now, 20_000), false);
    assert.equal(heartbeatTolerates(transient, now - 1, now, 20_000), false);
    // A lost reservation or any other failure always stops the push.
    const lost = new Error('Main integration reservation was lost or expired: another owner replaced the reservation');
    assert.equal(heartbeatTolerates(lost, now + 100_000, now, 20_000), false);
  },
);

/** HS2-ZGS7JP: a configured project whose CLI resolver reports the given effective strategy. */
function strategyFixture(selection, settings = {}) {
  const f = fixture();
  for (const path of [
    'scripts/browser-engines.mjs',
    'scripts/ci-first-breaker.mjs',
    'scripts/gate-browser-scope.mjs',
    'scripts/gate-ticket-profile.mjs',
    'scripts/gate-budget.mjs',
    'scripts/gate-browser-budget.mjs',
    'scripts/gate-timings.mjs',
    'scripts/platform-cfg.mjs',
    'scripts/test-profile.mjs',
  ])
    copyFileSync(resolve(source, path), resolve(f.repo, path));
  put(
    resolve(f.repo, '.hotsheet2/settings.json'),
    `${JSON.stringify({ ...settings, development_strategy: { version: 1, default: selection?.preset ?? 'ticket-assured' } })}\n`,
  );
  run('git', ['add', '--all'], f.repo, f.env);
  run('git', ['commit', '-m', 'Synthetic strategy'], f.repo, f.env);
  const cli = resolve(f.root, 'bin/hotsheet-cli');
  put(
    cli,
    '#!/bin/sh\ncase "$*" in *development-strategy-resolve*) ;; *) exit 1 ;; esac\nif [ -z "$HS2_TEST_SELECTION" ]; then echo "resolver unavailable" >&2; exit 2; fi\nprintf "%s\\n" "$HS2_TEST_SELECTION"\n',
    true,
  );
  return { ...f, env: { ...f.env, HS2_TEST_SELECTION: selection ? JSON.stringify(selection) : '' } };
}

const selectionFor = (preset) => ({
  preset,
  source: 'project',
  integration: preset === 'ticket-assured' || preset === 'ci-first' ? 'serial' : 'ci-staged',
  local_gate:
    { 'ticket-assured': 'full-local', 'steady-main': 'targeted', 'risk-guided': 'risk-selected' }[preset] ??
    'best-effort',
  require_green_main_sha: preset !== 'ci-first',
  attribute_red_ci_before_completion: true,
  green_main_goal_minutes: null,
  ...(preset === 'ci-first' ? { local_budget_minutes: 10 } : {}),
  push_without_receipt: preset === 'ci-first',
});

test(
  'HS2-ZGS7JP CI First pushes main without a full-gate receipt, keeping the reservation and remote checks',
  ROOT_TEST_OPTIONS,
  () => {
    const f = strategyFixture(selectionFor('ci-first'));
    try {
      put(f.env.HS2_TEST_FAIL, 'fail gate if it runs\n');
      const head = run('git', ['rev-parse', 'HEAD'], f.repo);
      const pushed = spawnSync('bash', ['scripts/push.sh'], { cwd: f.repo, env: f.env, encoding: 'utf8' });
      assert.equal(pushed.status, 0, pushed.stderr);
      assert.match(pushed.stderr, /CI First \(HS2-ZGS7JP\): pushing main without a full-gate receipt/);
      assert.match(pushed.stderr, /ci-gate\.mjs status --covers [0-9a-f]{40}/);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head);
      assert.equal(existsSync(f.env.HS2_TEST_GATE_LOG), false, 'no gate ran');
      assert.equal(existsSync(f.env.HS2_TEST_VERIFY_LOG), false, 'neither the push nor its hook required a receipt');
      assert.equal(readWindow(f.repo), null, 'the main-writer reservation was released');

      // Clean-checkout and fast-forward protections still hold.
      put(resolve(f.repo, 'seed'), 'dirty\n');
      assert.notEqual(spawnSync('bash', ['scripts/push.sh'], { cwd: f.repo, env: f.env, encoding: 'utf8' }).status, 0);
      run('git', ['checkout', '--', 'seed'], f.repo, f.env);
      run('git', ['reset', '--hard', 'HEAD~1'], f.repo, f.env);
      commit(f.repo, 'diverged', f.env);
      assert.notEqual(spawnSync('bash', ['scripts/push.sh'], { cwd: f.repo, env: f.env, encoding: 'utf8' }).status, 0);
      assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head, 'a non-fast-forward never lands');
    } finally {
      f.dispose();
    }
  },
);

test('HS2-KW2R9T a red CI First breaker requires the receipt until a covering green run', ROOT_TEST_OPTIONS, () => {
  const f = strategyFixture(selectionFor('ci-first'));
  try {
    const fakeOrigin = 'https://github.com/synthetic/recovery.git';
    run('git', ['remote', 'set-url', 'origin', fakeOrigin], f.repo, f.env);
    run('git', ['config', `url.${f.remote}.insteadOf`, fakeOrigin], f.repo, f.env);
    const adapter = resolve(f.repo, 'scripts/ci-first-breaker.mjs');
    const providerFixture = `
import { readFileSync as readFixture, writeFileSync as writeFixture } from 'node:fs';
globalThis.fetch = async (url, options) => {
  if (url.href !== 'https://api.github.com/repos/synthetic/recovery/actions/workflows/ci.yml/runs?branch=main&per_page=100')
    throw new Error('Unexpected CI endpoint');
  if (!process.execArgv.includes('--use-bundled-ca') || process.env.NODE_OPTIONS || process.env.NODE_USE_SYSTEM_CA ||
      options.redirect !== 'error' || process.env.HOTSHEET_TEST_SECRET_SENTINEL)
    throw new Error('CI child inherited unexpected state');
  const path = new URL('../.git/ci-fixture.json', import.meta.url);
  const payload = JSON.parse(readFixture(path, 'utf8'));
  if (!payload.responses) return new Response(JSON.stringify(payload));
  const workflow_runs = payload.responses.shift();
  writeFixture(path, JSON.stringify(payload));
  return new Response(JSON.stringify({ workflow_runs }));
};
`;
    put(adapter, providerFixture + readFileSync(adapter, 'utf8'));
    run('git', ['add', '--', 'scripts/ci-first-breaker.mjs'], f.repo, f.env);
    run('git', ['commit', '-m', 'Synthetic GitHub CI adapter'], f.repo, f.env);
    put(resolve(f.root, 'bin/gh'), '#!/bin/sh\nexit 99\n', true);
    const actualGit = run('sh', ['-c', 'command -v git'], f.repo);
    put(
      resolve(f.root, 'bin/git'),
      [
        '#!/bin/sh',
        'case "$*" in',
        '  "--no-replace-objects remote get-url --all origin"|"--no-replace-objects remote get-url --all --push origin")',
        `    printf '%s\\n' '${fakeOrigin}'; exit 0 ;;`,
        'esac',
        `exec "${actualGit}" "$@"`,
        '',
      ].join('\n'),
      true,
    );
    const push = (env = f.env) => spawnSync('bash', ['scripts/push.sh'], { cwd: f.repo, env, encoding: 'utf8' });
    const head = () => run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
    const first = head();
    assert.equal(push().status, 0);
    commit(f.repo, 'second-stop', f.env);
    const second = head();
    assert.equal(push().status, 0);
    run('git', ['fetch', 'origin', 'main'], f.repo, f.env);
    commit(f.repo, 'requires-receipt', f.env);
    const candidate = head();
    const updatedAt = new Date().toISOString();
    const result = (id, head_sha, conclusion) => ({
      id,
      head_sha,
      conclusion,
      updated_at: updatedAt,
      name: 'CI',
      event: 'workflow_dispatch',
      head_branch: 'main',
      status: 'completed',
    });
    const failures = [result(2, second, 'failure'), result(1, first, 'failure')];
    const report = (rows) => put(resolve(f.repo, '.git/ci-fixture.json'), JSON.stringify({ workflow_runs: rows }));
    report(failures);
    const env = {
      ...f.env,
      HOTSHEET_TEST_SECRET_SENTINEL: 'private fixture value outside the CI child',
      HS2_TEST_SELECTION: JSON.stringify({
        ...selectionFor('ci-first'),
        ci_first_circuit_breaker: { max_red_batches: 2, max_red_minutes: 120 },
      }),
    };
    const refused = push(env);
    assert.notEqual(refused.status, 0);
    assert.match(refused.stderr, /Too many distinct main commits have failed full CI/);
    assert.match(refused.stderr, /No exact-tree gate receipt/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), second);
    assert.equal(readWindow(f.repo), null);

    report([result(3, first, 'success'), failures[0]]);
    const held = push(env);
    assert.notEqual(held.status, 0);
    assert.match(held.stderr, /A covering full main CI success is still required/);

    run('bash', ['scripts/check.sh'], f.repo, env);
    const accepted = push(env);
    assert.equal(accepted.status, 0, accepted.stderr);
    assert.match(accepted.stderr, /CI First recovery \(HS2-KW2R9T\)/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), candidate);

    commit(f.repo, 'covering-green', f.env);
    report([result(4, second, 'success'), ...failures]);
    run('git', ['update-ref', 'refs/remotes/origin/main', second], f.repo, f.env);
    const stale = push(env);
    assert.notEqual(stale.status, 0);
    assert.match(stale.stderr, /Origin main changed after CI First observed it/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), candidate);
    run('git', ['fetch', 'origin', 'main'], f.repo, f.env);
    const resumed = push(env);
    assert.equal(resumed.status, 0, resumed.stderr);
    assert.match(resumed.stderr, /pushing main without a full-gate receipt/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), head());
    assert.equal(readWindow(f.repo), null);

    const lastPublished = head();
    run('git', ['fetch', 'origin', 'main'], f.repo, f.env);
    commit(f.repo, 'red-while-reserved', f.env);
    put(
      resolve(f.repo, '.git/ci-fixture.json'),
      JSON.stringify({
        responses: [
          [result(5, lastPublished, 'success')],
          [result(7, lastPublished, 'failure'), result(6, candidate, 'failure')],
        ],
      }),
    );
    const changed = push(env);
    assert.notEqual(changed.status, 0);
    assert.match(changed.stderr, /CI First publication evidence changed during reservation/);
    assert.equal(run('git', ['rev-parse', 'refs/heads/main'], f.remote), lastPublished);
    assert.equal(readWindow(f.repo), null);
  } finally {
    f.dispose();
  }
});

test('HS2-353K21 CI First publishes two held ticket commits in one protected update', ROOT_TEST_OPTIONS, () => {
  const f = strategyFixture(selectionFor('ci-first'), { push_policy: 'push-per-batch' });
  try {
    managed(f.repo, f.env);
    publication(f.repo, f.env, 'claim', 'unowned');
    const acquisition = remoteRef(f, ownerRef);
    const push = () =>
      spawnSync('bash', ['scripts/push.sh', '--standalone'], {
        cwd: f.repo,
        env: f.env,
        encoding: 'utf8',
      });
    const base = run('git', ['rev-parse', 'HEAD'], f.repo, f.env);
    const seeded = push();
    assert.equal(seeded.status, 0, seeded.stderr);
    const owner = remoteRef(f, ownerRef);
    const held = [];
    for (const path of ['ticket-one', 'ticket-two']) {
      commit(f.repo, path, f.env);
      run('bash', ['scripts/check.sh'], f.repo, f.env);
      held.push(run('git', ['rev-parse', 'HEAD'], f.repo, f.env));
      assert.equal(remoteRef(f, 'refs/heads/main'), base);
      assert.equal(remoteRef(f, ownerRef), owner);
    }

    const gitAt = (cwd) => (program, args) => spawnSync(program, args, { cwd, env: f.env, encoding: 'utf8' });
    for (const sha of held) assert.equal(isCovered(sha, base, gitAt(f.repo)), 'uncovered');

    const raw = gitAt(f.repo)('git', ['push', 'origin', 'HEAD:refs/heads/main']);
    assert.notEqual(raw.status, 0);
    assert.match(raw.stderr, /Managed main and integration updates require scripts\/push.sh/);
    assert.equal(remoteRef(f, 'refs/heads/main'), base);

    put(f.env.HS2_TEST_FAIL, 'fail if publication tries to repeat the local gate\n');
    const published = push();
    assert.equal(published.status, 0, published.stderr);
    assert.match(published.stderr, /CI First \(HS2-ZGS7JP\): pushing main without a full-gate receipt/);
    const tip = remoteRef(f, 'refs/heads/main');
    assert.equal(tip, held[1]);
    assert.deepEqual(run('git', ['rev-list', '--reverse', `${base}..${tip}`], f.remote, f.env).split('\n'), held);
    const marker = remoteRef(f, ownerRef);
    assert.equal(run('git', ['rev-parse', `${marker}^`], f.remote, f.env), owner);
    assert.deepEqual(JSON.parse(run('git', ['show', '-s', '--format=%B', marker], f.remote, f.env)).publication, {
      target: 'refs/heads/main',
      head: tip,
      acquisition,
    });
    assert.equal(readWindow(f.repo), null, 'the main-writer reservation was released');

    const green = latestGreenRun([
      {
        status: 'completed',
        conclusion: 'success',
        headBranch: 'main',
        event: 'workflow_dispatch',
        workflowName: 'CI',
        headSha: tip,
        databaseId: 1,
        createdAt: '2026-12-14T03:00:00Z',
      },
    ]);
    for (const sha of held) assert.equal(isCovered(sha, green.headSha, gitAt(f.remote)), 'covered');
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\n');
    assert.equal(existsSync(f.env.HS2_TEST_VERIFY_LOG), false);
  } finally {
    f.dispose();
  }
});

test('HS2-XAPR6V guarded host-only publication requires its exact receipt under CI First', ROOT_TEST_OPTIONS, () => {
  const f = strategyFixture(selectionFor('ci-first'));
  try {
    const push = () =>
      spawnSync('bash', ['scripts/push.sh', '--standalone', '--gate-arg=--host-only'], {
        cwd: f.repo,
        env: f.env,
        encoding: 'utf8',
      });
    const remoteHead = () => run('git', ['for-each-ref', '--format=%(objectname)', 'refs/heads/main'], f.remote);
    const assertRefused = (expectedRemote) => {
      const refused = push();
      assert.notEqual(refused.status, 0);
      assert.match(refused.stderr, /No exact-tree gate receipt/);
      assert.match(refused.stderr, /scripts\/check\.sh --host-only/);
      assert.doesNotMatch(refused.stderr, /CI First \(HS2-ZGS7JP\)/);
      assert.equal(readWindow(f.repo), null);
      assert.equal(remoteHead(), expectedRemote);
    };

    assertRefused('');
    assert.equal(existsSync(f.env.HS2_TEST_GATE_LOG), false);
    run('bash', ['scripts/check.sh'], f.repo, f.env);
    assertRefused('');

    run('bash', ['scripts/check.sh', '--host-only'], f.repo, f.env);
    const beforePublish = readFileSync(f.env.HS2_TEST_VERIFY_LOG, 'utf8');
    const head = run('git', ['rev-parse', 'HEAD'], f.repo);
    const published = push();
    assert.equal(published.status, 0, published.stderr);
    assert.doesNotMatch(published.stderr, /ci-gate\.mjs status --covers|pushing main without a full-gate receipt/);
    assert.equal(remoteHead(), head);
    assert.equal(readWindow(f.repo), null);
    assert.equal(readFileSync(f.env.HS2_TEST_VERIFY_LOG, 'utf8'), `${beforePublish}verify\nverify\nverify\n`);

    commit(f.repo, 'changed after host-only proof', f.env);
    assertRefused(head);
    assert.equal(readFileSync(f.env.HS2_TEST_GATE_LOG, 'utf8'), 'gate\ngate\n');
  } finally {
    f.dispose();
  }
});

for (const preset of ['ticket-assured', 'steady-main', 'risk-guided', null])
  test(
    `HS2-ZGS7JP ${preset ?? 'an unresolvable strategy'} still refuses a main push without a receipt`,
    ROOT_TEST_OPTIONS,
    () => {
      const f = strategyFixture(preset && selectionFor(preset));
      try {
        const refused = spawnSync('bash', ['scripts/push.sh'], { cwd: f.repo, env: f.env, encoding: 'utf8' });
        assert.notEqual(refused.status, 0);
        assert.match(refused.stderr, /No exact-tree gate receipt/);
        assert.doesNotMatch(refused.stderr, /CI First \(HS2-ZGS7JP\)/);
        // HS2-Y183ZJ: an unresolvable strategy names the cause instead of refusing silently.
        if (!preset) assert.match(refused.stderr, /could not be resolved: .*Rebuild hotsheet-cli/);
        assert.equal(readWindow(f.repo), null);
        assert.equal(
          spawnSync('git', ['rev-parse', '--verify', '--quiet', 'refs/heads/main'], {
            cwd: f.remote,
            env: withoutGitRepositoryEnv(process.env),
            encoding: 'utf8',
          }).stdout.trim(),
          '',
        );
      } finally {
        f.dispose();
      }
    },
  );

test('HS2-A516X3 a failed fixture command names its exit status, signal and output', () => {
  assert.throws(
    () => run('sh', ['-c', 'echo synthetic-out; echo synthetic-err >&2; exit 7'], source),
    (error) => {
      assert.match(error.message, /^sh -c .* failed: exit status 7, signal none\n/);
      assert.match(error.message, /--- stderr ---\nsynthetic-err\n--- stdout ---\nsynthetic-out$/);
      assert.equal(error.cause.status, 7);
      return true;
    },
  );
  assert.throws(() => run('sh', ['-c', 'kill -TERM $$'], source), /failed: exit status none, signal SIGTERM\n/);
});

test('HS2-RCKZSE a release train promotes only with an open departure from the tested tip', async () => {
  const tip = 'a'.repeat(40);
  const other = 'b'.repeat(40);
  const waiting = { open_departure: null, next_departure_at: 1_800_003_600 };
  assert.equal(trainRefusal(null, tip, other), null, 'no train: plain ci-staged promotion');
  assert.match(trainRefusal(waiting, tip, tip), /no departure is open.*2027-01-15T09:00:00\.000Z.*train-depart/s);
  assert.match(trainRefusal({ open_departure: null }, tip, tip), /only on command/);
  const open = { open_departure: { id: 'command-1', source: 'command', at: 1 } };
  assert.match(trainRefusal(open, tip, other), /check out the train tip a{40} and run scripts\/check\.sh --full/);
  assert.equal(trainRefusal(open, tip, tip), null);

  const calls = [];
  const deps = (status) => ({
    declared: () => true,
    read: async () => (calls.push('read'), status),
    verify: async () => calls.push('verify'),
    head: () => tip,
  });
  const promote = { mode: 'promote', promote: tip };
  assert.deepEqual(await releaseTrainGate('/repo', promote, deps(open)), open);
  assert.deepEqual(calls, ['read', 'verify'], 'the full-gate receipt is verified after the departure check');
  calls.length = 0;
  await assert.rejects(releaseTrainGate('/repo', promote, deps(waiting)), /no departure is open/);
  assert.deepEqual(calls, ['read'], 'a refused train never reaches the receipt or the push');
  calls.length = 0;
  assert.equal(await releaseTrainGate('/repo', promote, deps(null)), null);
  assert.deepEqual(calls, ['read']);
  calls.length = 0;
  // Ordinary pushes and projects without a declared train never ask the CLI.
  assert.equal(await releaseTrainGate('/repo', { mode: 'main' }, deps(open)), null);
  assert.equal(await releaseTrainGate('/repo', promote, { ...deps(open), declared: () => false }), null);
  assert.deepEqual(calls, []);
  await assert.rejects(
    releaseTrainGate('/repo', promote, {
      ...deps(open),
      verify: async () => {
        throw new Error('Release train (HS2-RCKZSE): no full-gate receipt for the train tip.');
      },
    }),
    /no full-gate receipt/,
  );
});

test('HS2-RCKZSE only a committed custom strategy with release_train declares a train', () => {
  const root = mkdtempSync(resolve(tmpdir(), 'hs2-rckzse-'));
  try {
    assert.equal(declaresReleaseTrain(root), false);
    const write = (policy) =>
      put(resolve(root, '.hotsheet2/settings.json'), JSON.stringify({ development_strategy: policy }));
    write({ version: 2, default: 'steady-main' });
    assert.equal(declaresReleaseTrain(root), false);
    write({ version: 2, custom: { fast: { integration: 'ci-staged' } } });
    assert.equal(declaresReleaseTrain(root), false);
    write({ version: 3, custom: { nightly: { integration: 'ci-staged', release_train: {} } } });
    assert.equal(declaresReleaseTrain(root), true);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
