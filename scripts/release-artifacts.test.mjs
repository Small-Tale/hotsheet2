import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import test from 'node:test';
import { buildReleaseArtifacts, stageHeadless } from './release-artifacts.mjs';
import { releaseFixture } from './release-test-fixture.mjs';
import { nativeReleasePlan } from './release-native.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

function fixture(t) {
  const f = releaseFixture(t);
  const version = '2.0.0-beta.1'; const sha = 'a'.repeat(40);
  const output = `${f.root}-output`;
  t.after(() => rmSync(output, { recursive: true, force: true }));
  const header = Buffer.alloc(128); Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1]).copy(header); header.writeUInt16LE(62, 18);
  f.write('LICENSE', 'Synthetic project license.');
  f.write('node-license.txt', 'Synthetic Node and bundled third-party notices.');
  for (const name of ['node', 'hotsheet-cli', 'hotsheet-server', 'hotsheet-migrate', 'hotsheet-mcp']) {
    const path = join(f.root, `clients/web/src-tauri/binaries/${name}-x86_64-unknown-linux-gnu`);
    mkdirSync(join(f.root, 'clients/web/src-tauri/binaries'), { recursive: true }); writeFileSync(path, header, { mode: 0o755 });
  }
  for (const name of ['github', 'gitlab', 'jira']) {
    const directory = join(f.root, `clients/web/src-tauri/resources/ticket-sources/${name}/bin`);
    mkdirSync(directory, { recursive: true }); writeFileSync(join(directory, `hs-ticket-source-${name}`), header, { mode: 0o755 });
  }
  // HS2-FDNC72: the packaged ai_drive plugin travels beside the ticket sources.
  const drive = join(f.root, 'clients/web/src-tauri/resources/ai-drives/ai-drive/bin');
  mkdirSync(drive, { recursive: true }); writeFileSync(join(drive, 'hs-ai-drive'), header, { mode: 0o755 });
  // HS2-4JVJEV: so does the packaged notifier plugin.
  const notifiers = join(f.root, 'clients/web/src-tauri/resources/notifiers/notifiers/bin');
  mkdirSync(notifiers, { recursive: true }); writeFileSync(join(notifiers, 'hs-notifier'), header, { mode: 0o755 });
  // HS2-EPAEFN: and the packaged claim-backends bridge.
  const claimBackends = join(f.root, 'clients/web/src-tauri/resources/claim-backends/claim-backends/bin');
  mkdirSync(claimBackends, { recursive: true }); writeFileSync(join(claimBackends, 'hs-claim-backend'), header, { mode: 0o755 });
  f.write('clients/web/src-tauri/resources/migrator/src/export.mjs', '// synthetic migrator');
  f.write('clients/web/src-tauri/resources/plugins/codex/SKILL.md', 'Synthetic plugin');
  for (const project of ['clients/web', 'migrator']) {
    f.write(`${project}/node_modules/example/package.json`, { name: 'example', version: '1.0.0', license: 'MIT' });
    f.write(`${project}/node_modules/example/LICENSE`, 'Synthetic npm license');
  }
  const calls = [];
  let failBuild = false; let concurrent = false;
  const command = (program, args, settings) => {
    calls.push([program, ...args]);
    if (program === 'git') {
      if (args[0] === 'status') return '';
      if (args[0] === 'branch') return 'artifact-fixture';
      return args[1] === 'HEAD' ? sha : args[1] === '--git-dir' ? '.git/worktrees/artifacts' : '.git';
    }
    if (program === 'npm') { if (concurrent) f.write('Cargo.toml', 'Concurrent user edit'); if (failBuild) throw new Error('Synthetic native build failure'); return ''; }
    if (program === 'cargo') return args[0] === 'metadata' ? JSON.stringify({ packages: [{ name: 'synthetic', version, license: 'MIT', manifest_path: join(f.root, 'Cargo.toml') }] }) : '';
    if (program === process.execPath && args[0] === 'scripts/bundle-desktop.mjs') { f.write(`clients/web/src-tauri/target/release/bundle/appimage/Hot Sheet 2_${version}_amd64.AppImage`, 'Synthetic installer'); return ''; }
    if (basename(program) === 'node') return 'v22.0.0';
    if (basename(program).startsWith('hotsheet-')) return `${basename(program)} ${version}\n`;
    if (program === 'tar') return execFileSync(program, args, settings);
    throw new Error(`Unexpected command: ${program} ${args.join(' ')}`);
  };
  const run = (...args) => buildReleaseArtifacts(['--version', version, '--sha', sha, '--output', output, ...args], { root: f.root, command, platform: 'linux', arch: 'x64', environment: { PATH: process.env.PATH, HOTSHEET_DESKTOP_NODE_LICENSE: join(f.root, 'node-license.txt') }, log: () => {} });
  return { ...f, output, version, sha, run, calls, fail: (value) => { failBuild = value; }, concurrent: () => { concurrent = true; } };
}

test('HS2-Y17V12 packaging stages the installed headless layout and retains pending acceptance', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const before = f.read('Cargo.toml');
  assert.equal(f.run('--dry-run'), 0); assert.equal(existsSync(f.output), false);
  assert.equal(f.run(), 0);
  assert.equal(f.read('Cargo.toml'), before, 'source stamping is restored exactly');
  const record = JSON.parse(readFileSync(join(f.output, 'build-record.json'), 'utf8'));
  assert.equal(record.assets.length, 3);
  assert.equal(record.verification.checks.architecture, 'passed');
  assert.equal(record.verification.checks.runtime_version, 'passed');
  for (const name of ['sidecar_startup', 'clean_install', 'upgrade', 'licenses', 'supported_baseline', 'signed_checksums']) assert.equal(record.verification.checks[name], 'pending');
  const archive = join(f.output, record.assets.find((entry) => entry.role === 'headless').name);
  const members = execFileSync('tar', ['-tzf', archive], { encoding: 'utf8' });
  assert.match(members, /runtime\/bin\/hotsheet-cli/);
  assert.match(members, /runtime\/share\/hotsheet2\/ticket-sources\/github\/bin\/hs-ticket-source-github/);
  assert.match(members, /runtime\/share\/hotsheet2\/ai-drives\/ai-drive\/bin\/hs-ai-drive/);
  assert.match(members, /runtime\/share\/hotsheet2\/notifiers\/notifiers\/bin\/hs-notifier/);
  assert.match(members, /runtime\/share\/hotsheet2\/claim-backends\/claim-backends\/bin\/hs-claim-backend/);
  assert.match(members, /migrator\/src\/export.mjs/);
  assert.match(members, /THIRD-PARTY-LICENSES.json/);
  assert.throws(() => f.run(), /already exists/);
  assert.ok(f.calls.every((call) => !call.includes('push') && !call.includes('release')), 'preparation never publishes');
});

test('HS2-Y17V12 build failure restores only owned stamps and records failure', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t); const original = f.read('Cargo.toml'); f.fail(true);
  assert.throws(() => f.run(), /native build failure/);
  assert.equal(f.read('Cargo.toml'), original);
  assert.equal(JSON.parse(readFileSync(join(f.output, 'build-record.json'), 'utf8')).status, 'failed');
  const changed = fixture(t); changed.fail(true); changed.concurrent();
  assert.throws(() => changed.run(), /changed concurrently/);
  assert.equal(changed.read('Cargo.toml'), 'Concurrent user edit');
  assert.equal(JSON.parse(changed.read('package.json')).version, '0.0.0', 'other owned stamps still restore');
});

test('HS2-Y17V12 existing headless staging is never overwritten', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t); const plan = nativeReleasePlan(f.version, { platform: 'linux', arch: 'x64' });
  const destination = join(f.root, 'stage');
  stageHeadless(f.root, destination, plan);
  assert.throws(() => stageHeadless(f.root, destination, plan), /already exists/);
});
