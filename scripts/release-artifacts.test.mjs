import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import test from 'node:test';
import { buildReleaseArtifacts, stageHeadless } from './release-artifacts.mjs';
import { releaseFixture } from './release-test-fixture.mjs';
import { APPLE_RELEASE_IDENTITY, nativeReleasePlan } from './release-native.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const HOSTS = {
  linux: { platform: 'linux', arch: 'x64', triple: 'x86_64-unknown-linux-gnu', installer: (version) => `appimage/Hot Sheet 2_${version}_amd64.AppImage` },
  macos: { platform: 'darwin', arch: 'arm64', triple: 'aarch64-apple-darwin', installer: () => 'dmg/Hot Sheet 2_2.0.0_aarch64.dmg' },
  windows: { platform: 'win32', arch: 'x64', triple: 'x86_64-pc-windows-msvc', installer: () => 'nsis/Hot Sheet 2_setup.exe' },
};

function fixture(t, { host = 'linux', environment = {} } = {}) {
  const f = releaseFixture(t);
  const h = HOSTS[host];
  const version = '2.0.0-beta.1'; const sha = 'a'.repeat(40);
  const output = `${f.root}-output`;
  t.after(() => rmSync(output, { recursive: true, force: true }));
  const header = Buffer.alloc(128);
  if (host === 'macos') { header.writeUInt32LE(0xfeedfacf); header.writeUInt32LE(0x100000c, 4); }
  else { Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1]).copy(header); header.writeUInt16LE(62, 18); }
  f.write('LICENSE', 'Synthetic project license.');
  f.write('node-license.txt', 'Synthetic Node and bundled third-party notices.');
  for (const name of ['node', 'hotsheet-cli', 'hotsheet-server', 'hotsheet-migrate', 'hotsheet-mcp']) {
    const path = join(f.root, `clients/web/src-tauri/binaries/${name}-${h.triple}`);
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
  const calls = []; const environments = [];
  let failBuild = false; let concurrent = false;
  const command = (program, args, settings) => {
    calls.push([program, ...args]); environments.push(settings?.env ?? {});
    if (program === 'git') {
      if (args[0] === 'status') return '';
      if (args[0] === 'branch') return 'artifact-fixture';
      return args[1] === 'HEAD' ? sha : args[1] === '--git-dir' ? '.git/worktrees/artifacts' : '.git';
    }
    if (program === 'npm') { if (concurrent) f.write('Cargo.toml', 'Concurrent user edit'); if (failBuild) throw new Error('Synthetic native build failure'); return ''; }
    if (program === 'cargo') return args[0] === 'metadata' ? JSON.stringify({ packages: [{ name: 'synthetic', version, license: 'MIT', manifest_path: join(f.root, 'Cargo.toml') }] }) : '';
    if (program === process.execPath && args[0] === 'scripts/bundle-desktop.mjs') { f.write(`clients/web/src-tauri/target/release/bundle/${h.installer(version)}`, 'Synthetic installer'); return ''; }
    if (program === 'codesign') return '';
    if (program === 'ditto') { writeFileSync(args.at(-1), 'Synthetic ZIP'); return ''; }
    if (basename(program) === 'node') return 'v22.0.0';
    if (basename(program).startsWith('hotsheet-')) return `${basename(program)} ${version}\n`;
    if (program === 'tar') return execFileSync(program, args, settings);
    throw new Error(`Unexpected command: ${program} ${args.join(' ')}`);
  };
  const run = (...args) => buildReleaseArtifacts(['--version', version, '--sha', sha, '--output', output, ...args], { root: f.root, command, platform: h.platform, arch: h.arch, environment: { PATH: process.env.PATH, HOTSHEET_DESKTOP_NODE_LICENSE: join(f.root, 'node-license.txt'), ...environment }, log: () => {} });
  const record = () => JSON.parse(readFileSync(join(output, 'build-record.json'), 'utf8'));
  return { ...f, output, version, sha, run, calls, environments, record, fail: (value) => { failBuild = value; }, concurrent: () => { concurrent = true; } };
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
  for (const name of ['sidecar_startup', 'clean_install', 'upgrade', 'licenses', 'supported_baseline']) assert.equal(record.verification.checks[name], 'pending');
  assert.equal(record.verification.checks.signed_checksums, undefined, 'beta checksums are plain SHA-256');
  assert.equal(record.signing, 'none');
  assert.deepEqual(record.assets.map((entry) => entry.name), ['hotsheet2-2.0.0-beta.1-linux-x86_64.AppImage', 'hotsheet2-2.0.0-beta.1-linux-x86_64-headless.tar.gz', 'hotsheet2-2.0.0-beta.1-linux-x86_64-licenses.json']);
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

test('HS2-Y17V12 Windows is outside the beta release set and refuses before any build', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t, { host: 'windows' });
  const config = JSON.parse(f.read('release.json')); config.windowsCertificateThumbprint = 'A'.repeat(40); f.write('release.json', config);
  assert.throws(() => f.run('--dry-run'), /windows-x86_64 is not in this release's target set/);
  assert.equal(existsSync(f.output), false);
  assert.deepEqual(f.calls, []);
});

test('HS2-Y17V12 an unsigned macOS build never signs, notarizes or sees ambient Apple variables', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t, { host: 'macos', environment: { APPLE_SIGNING_IDENTITY: APPLE_RELEASE_IDENTITY, APPLE_API_KEY: 'synthetic' } });
  assert.equal(f.run('--unsigned'), 0);
  assert.ok(f.calls.every(([program]) => !['codesign', 'xcrun', 'spctl'].includes(program)), 'no signing or notarization tools run');
  assert.ok(f.calls.some((call) => call[1] === 'scripts/bundle-desktop.mjs' && call.includes('--no-sign')));
  assert.ok(f.environments.every((env) => Object.keys(env).every((name) => !name.startsWith('APPLE_'))));
  const record = f.record();
  assert.equal(record.signing, 'unsigned'); assert.equal(record.status, 'prepared-unsigned-local-verification');
  for (const name of ['developer_id', 'notarized', 'stapled', 'clean_account']) assert.equal(record.verification.checks[name], 'pending');
  assert.deepEqual(record.assets.map((entry) => entry.name), ['hotsheet2-2.0.0-beta.1-macos-arm64.dmg', 'hotsheet2-2.0.0-beta.1-macos-arm64-headless.zip', 'hotsheet2-2.0.0-beta.1-macos-arm64-licenses.json']);
});

test('HS2-Y17V12 a signed macOS build verifies Developer ID and leaves notarization to the maintainer', ROOT_TEST_OPTIONS, (t) => {
  assert.throws(() => fixture(t, { host: 'macos' }).run('--dry-run'), /Developer ID Application identity/);
  const f = fixture(t, { host: 'macos', environment: { APPLE_SIGNING_IDENTITY: APPLE_RELEASE_IDENTITY } });
  assert.equal(f.run(), 0);
  assert.ok(f.calls.every(([program]) => program !== 'xcrun'), 'no notarytool or stapler during the build');
  assert.equal(f.calls.filter((call) => call[0] === 'codesign' && call[1] === '--force').length, 11, 'each runtime and plugin executable is Developer ID signed');
  assert.ok(f.calls.some((call) => call[0] === 'codesign' && call.includes('--deep')));
  const record = f.record();
  assert.equal(record.signing, 'developer-id'); assert.equal(record.status, 'prepared-awaiting-notarization');
  assert.equal(record.verification.checks.developer_id, 'passed');
  for (const name of ['notarized', 'stapled', 'clean_account']) assert.equal(record.verification.checks[name], 'pending');
});
