import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { releaseArguments, releaseMain, nextBeta } from './release.mjs';
import { releaseFixture } from './release-test-fixture.mjs';
import { syncReleaseVersion } from './release-version.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';
import { RELEASE_PLATFORM_JOBS } from './release-platform-gate.mjs';
import { releaseAssetFixture, syntheticSigner } from './release-artifact-test-fixture.mjs';
import { assetDigest } from './release-artifact-manifest.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

const cleanEnvironment = withoutGitRepositoryEnv(process.env);

function repository(t) {
  const f = releaseFixture(t);
  const config = JSON.parse(f.read('release.json')); config.checksumSigningFingerprint = 'A'.repeat(40); f.write('release.json', config);
  f.write('.github/workflows/release.yml', '# Synthetic workflow fixture\n');
  f.write('CHANGELOG.md', '# Changelog\n\n## Unreleased\n\nCurated future note.\n');
  f.write('.gitignore', 'node_modules/\n');
  syncReleaseVersion(f.root, '2.0.0', { write: true });
  const git = (...args) => execFileSync('git', args, { cwd: f.root, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
  git('init', '-b', 'main');
  git('config', 'user.name', 'Synthetic Release');
  git('config', 'user.email', 'release@example.invalid');
  git('add', '--', '.');
  git('commit', '-m', 'Synthetic baseline');
  const base = git('rev-parse', 'HEAD');
  const statePath = join(f.root, '.git/hotsheet-release-state.json');
  const notes = join(f.root, '.git/reviewed.md');
  writeFileSync(notes, 'Reviewed synthetic release notes.\n');
  const calls = [];
  let remote = base;
  let failCommit = false;
  let failGate = false;
  const command = (program, args, options = {}) => {
    calls.push([program, ...args]);
    if (program === 'gpg' && args[0] === '--version') return 'Synthetic GPG';
    if (program === 'gh') {
      if (args[0] === '--version') return 'synthetic gh';
      if (args[1]?.includes('/workflows/platforms.yml/runs?')) return JSON.stringify([{ workflow_runs: [] }]);
      throw new Error(`Unexpected GitHub operation: ${args.join(' ')}`);
    }
    if (program === 'git' && args[0] === 'remote') return 'git@github.com:Small-Tale/hotsheet2.git';
    if (program === 'git' && args[0] === 'ls-remote') return `${remote}\trefs/heads/main\n`;
    if (program === 'git' && args[0] === 'commit' && failCommit) throw new Error('Synthetic interrupted commit');
    if (program === process.execPath && args[0].includes('prettier')) return options.input;
    if (program === 'bash') {
      if (args[0] === 'scripts/push.sh') { remote = git('rev-parse', 'HEAD'); return ''; }
      if (args[0] === 'scripts/check.sh') { if (failGate) throw new Error('Synthetic gate failure'); return ''; }
      throw new Error('Unexpected shell command');
    }
    return execFileSync(program, args, { ...options, env: withoutGitRepositoryEnv(options.env ?? cleanEnvironment), stdio: ['pipe', 'pipe', 'pipe'] });
  };
  return { ...f, git, base, notes, calls, statePath, command, state: () => JSON.parse(readFileSync(statePath, 'utf8')), failCommit: (value) => { failCommit = value; }, failGate: (value) => { failGate = value; }, invoke: (args = []) => releaseMain(['--notes', notes, ...args], { root: f.root, command, log: () => {}, now: () => new Date('2026-12-15T00:00:00Z') }) };
}

test('HS2-7MGYJQ arguments and beta numbering reject ambiguous input', ROOT_TEST_OPTIONS, () => {
  assert.equal(nextBeta('2.0.0', ['v2.0.0-beta.1', 'v2.0.0-beta.9', 'v2.1.0-beta.30', 'unrelated']).version, '2.0.0-beta.10');
  assert.deepEqual(releaseArguments(['--beta', '--dry-run', '--version', '2.0.0']), { '--beta': true, '--dry-run': true, '--version': '2.0.0' });
  for (const args of [['--version'], ['--unknown'], ['--beta', '--beta'], ['--notes', '--beta']]) assert.throws(() => releaseArguments(args));
});

test('HS2-7MGYJQ beta dry run and missing Platforms proof never mutate source or tag', ROOT_TEST_OPTIONS, (t) => {
  const f = repository(t);
  assert.equal(f.invoke(['--beta', '--dry-run']), 0);
  assert.equal(existsSync(f.statePath), false);
  assert.equal(f.git('status', '--porcelain'), '');
  assert.equal(f.invoke(['--beta', '--skip-checks']), 2);
  assert.equal(f.git('rev-parse', 'HEAD'), f.base);
  assert.equal(f.git('tag', '--list'), '');
  assert.equal(f.state().version, '2.0.0-beta.1');
  assert.ok(f.calls.some((call) => call[1] === 'scripts/check.sh'));
  assert.equal(f.invoke(['--beta']), 2);
  assert.ok(f.calls.some((call) => call.includes('--verify-receipt')));
  assert.ok(!f.calls.some((call) => call.includes('create') || call.includes('push')));
});

test('HS2-7MGYJQ stable preparation resumes exact staged bytes after interrupted commit', ROOT_TEST_OPTIONS, (t) => {
  const f = repository(t);
  f.failCommit(true);
  assert.throws(() => f.invoke(['--version', '2.1.0']), /interrupted commit/);
  assert.equal(f.git('rev-parse', 'HEAD'), f.base);
  assert.match(f.read('CHANGELOG.md'), /## \[2.1.0\][\s\S]*Curated future note\./);
  assert.equal(f.state().prepared_tree, f.git('write-tree'));
  f.failCommit(false);
  assert.equal(f.invoke(['--version', '2.1.0']), 2);
  const committed = f.git('rev-parse', 'HEAD');
  assert.notEqual(committed, f.base);
  assert.equal(f.git('log', '-1', '--format=%s'), 'release: v2.1.0');
  assert.equal(f.git('status', '--porcelain'), '');
  assert.equal(f.invoke(['--version', '2.1.0']), 2);
  assert.equal(f.git('rev-parse', 'HEAD'), committed, 'resume creates no duplicate commit');
  assert.equal(f.git('tag', '--list'), '');
});

test('HS2-7MGYJQ interrupted gate resumes the committed candidate without bypass', ROOT_TEST_OPTIONS, (t) => {
  const f = repository(t);
  f.failGate(true);
  assert.throws(() => f.invoke(['--version', '2.1.0']), /gate failure/);
  const state = f.state();
  state.commit = state.base; // Simulate a crash immediately after Git committed.
  writeFileSync(f.statePath, JSON.stringify(state));
  f.failGate(false);
  assert.equal(f.invoke(['--version', '2.1.0']), 2);
  assert.equal(f.state().commit, f.git('rev-parse', 'HEAD'));
  assert.equal(f.git('rev-list', '--count', 'HEAD'), '2');
});

test('HS2-7MGYJQ dirty work, changed notes, moved HEAD and corrupt saved paths refuse', ROOT_TEST_OPTIONS, (t) => {
  const f = repository(t);
  f.write('unrelated.txt', 'Preserve this edit');
  assert.throws(() => f.invoke(['--beta']), /unrelated edits/);
  assert.equal(existsSync(f.statePath), false);
  f.git('add', '--', 'unrelated.txt');
  f.git('commit', '-m', 'Unpublished work');
  assert.throws(() => f.invoke(['--beta']), /exact published main/);
  const state = { schema: 1, repository: 'Small-Tale/hotsheet2', beta: false, version: '2.1.0', tag: 'v2.1.0', base: f.git('rev-parse', 'HEAD'), commit: f.git('rev-parse', 'HEAD'), notes: 'Reviewed synthetic release notes.', planned_files: { '../outside': 'refuse' } };
  writeFileSync(f.statePath, JSON.stringify(state));
  assert.throws(() => f.invoke(), /prepared file set/);
  delete state.planned_files;
  state.beta = true; state.version = '2.0.0-beta.1'; state.tag = 'v2.0.0-beta.1';
  writeFileSync(f.statePath, JSON.stringify(state));
  writeFileSync(f.notes, 'Different notes');
  assert.throws(() => f.invoke(['--beta']), /notes differ/);
  writeFileSync(f.notes, state.notes);
  f.git('commit', '--allow-empty', '-m', 'Moved HEAD');
  assert.throws(() => f.invoke(['--beta']), /HEAD moved/);
});

test('HS2-7MGYJQ real command subprocess refuses a non-shipping branch before external work', ROOT_TEST_OPTIONS, (t) => {
  const f = repository(t);
  f.git('switch', '-c', 'synthetic-review');
  const script = new URL('./release.mjs', import.meta.url);
  const result = spawnSync(process.execPath, [fileURLToPath(script), '--beta', '--notes', f.notes], { cwd: f.root, encoding: 'utf8', env: { ...withoutGitRepositoryEnv(process.env), GH_TOKEN: '', GITHUB_TOKEN: '' } });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /clean main checkout/);
  assert.equal(existsSync(f.statePath), false);
  assert.equal(f.git('tag', '--list'), '');
});

test('HS2-7MGYJQ annotated beta push to a real isolated remote resumes interrupted draft upload', ROOT_TEST_OPTIONS, (t) => {
  const f = repository(t);
  const config = JSON.parse(f.read('release.json')); config.checksumSigningFingerprint = 'A'.repeat(40);
  f.write('release.json', config);
  const sha = f.git('rev-parse', 'HEAD');
  const remote = `${f.root}-remote`; mkdirSync(remote);
  t.after(() => rmSync(remote, { recursive: true, force: true }));
  execFileSync('git', ['init', '--bare', remote], { env: withoutGitRepositoryEnv(process.env), stdio: 'ignore' });
  f.git('remote', 'add', 'origin', remote); f.git('push', 'origin', 'main');
  const assets = releaseAssetFixture(t, { sha });
  const run = { id: 42, run_attempt: 1, head_sha: sha, repository: { full_name: 'Small-Tale/hotsheet2' }, path: '.github/workflows/platforms.yml', name: 'Platforms', event: 'workflow_dispatch', status: 'completed', conclusion: 'success' };
  const jobs = RELEASE_PLATFORM_JOBS.map((name) => ({ name, run_id: 42, run_attempt: 1, head_sha: sha, status: 'completed', conclusion: 'success' }));
  let draft; let interrupt = true; let uploads = 0;
  const command = (program, args, settings) => {
    if (program === 'gpg') return args[0] === '--version' ? 'Synthetic GPG' : syntheticSigner(program, args);
    if (program === 'git' && ['ls-remote', 'push'].includes(args[0])) return execFileSync(program, args, { ...settings, env: withoutGitRepositoryEnv(settings.env ?? cleanEnvironment), stdio: ['pipe', 'pipe', 'pipe'] });
    if (program !== 'gh' || args[0] === '--version') return f.command(program, args, settings);
    if (args[0] === 'api' && args[1].includes('/actions/runs/')) return JSON.stringify(args[1].includes('/jobs?') ? [{ jobs }] : run);
    if (args[0] === 'api' && args[1].includes('/releases/tags/')) { if (!draft) throw new Error('HTTP 404'); return JSON.stringify(draft); }
    if (args[0] === 'release' && args[1] === 'create') { draft = { draft: true, tag_name: args[2], target_commitish: sha, body: readFileSync(f.notes, 'utf8').trim(), prerelease: true, assets: [] }; return ''; }
    if (args[0] === 'release' && args[1] === 'upload') {
      if (interrupt && uploads === 2) throw new Error('Synthetic interrupted upload');
      const name = basename(args[3]); const bytes = assetDigest(assets.directory, name);
      assert.ok(!draft.assets.some((entry) => entry.name === name), 'resume never overwrites an uploaded asset');
      draft.assets.push({ name, size: bytes.size, digest: `sha256:${bytes.sha256}` }); uploads += 1; return '';
    }
    throw new Error(`Unexpected release command ${args.join(' ')}`);
  };
  const invoke = () => releaseMain(['--beta', '--notes', f.notes, '--assets', assets.directory, '--platform-run', '42'], { root: f.root, command, log: () => {} });
  assert.throws(invoke, /interrupted upload/);
  assert.equal(f.git('cat-file', '-t', 'refs/tags/v2.0.0-beta.1'), 'tag');
  assert.match(f.git('ls-remote', 'origin', 'refs/tags/v2.0.0-beta.1^{}'), new RegExp(`^${sha}`));
  assert.equal(f.git('rev-parse', 'HEAD'), sha, 'beta makes no source commit');
  assert.equal(draft.assets.length, 2); assert.equal(existsSync(f.statePath), true);
  interrupt = false;
  assert.equal(invoke(), 0); assert.equal(uploads, 19); assert.equal(draft.draft, true, 'only CI may publish');
  assert.equal(existsSync(f.statePath), false); assert.equal(f.git('status', '--porcelain'), '');
});
