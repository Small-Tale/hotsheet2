import assert from 'node:assert/strict';
import { appendFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { assetDigest } from './release-artifact-manifest.mjs';
import { notarizeReleaseArtifacts } from './release-notarize.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const dmgId = 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee';
const zipId = '11111111-2222-3333-4444-555555555555';

// Synthetic prepared output shaped like release-artifacts' signed macOS build record.
function prepared(t, overrides = {}) {
  const output = mkdtempSync(join(tmpdir(), 'hs2-release-notarize-'));
  t.after(() => rmSync(output, { recursive: true, force: true }));
  const names = [['hotsheet2-2.0.0-beta.1-macos-arm64.dmg', 'installer'], ['hotsheet2-2.0.0-beta.1-macos-arm64-headless.zip', 'headless'], ['hotsheet2-2.0.0-beta.1-macos-arm64-licenses.json', 'licenses']];
  for (const [name] of names) writeFileSync(join(output, name), `Synthetic ${name}\n`);
  const checks = Object.fromEntries(['architecture', 'runtime_version', 'sidecar_startup', 'clean_install', 'upgrade', 'licenses', 'developer_id', 'notarized', 'stapled', 'clean_account'].map((name) => [name, ['architecture', 'runtime_version', 'developer_id'].includes(name) ? 'passed' : 'pending']));
  const record = { schema: 1, version: '2.0.0-beta.1', source_sha: 'a'.repeat(40), target: 'macos-arm64', signing: 'developer-id', status: 'prepared-awaiting-notarization', verification: { source_sha: 'a'.repeat(40), version: '2.0.0-beta.1', checks, evidence: ['build-record.json: synthetic'] }, assets: names.map(([name, role]) => ({ name, target: 'macos-arm64', role, ...assetDigest(output, name) })), ...overrides };
  writeFileSync(join(output, 'build-record.json'), `${JSON.stringify(record, null, 2)}\n`);
  const calls = [];
  const command = (program, args) => {
    calls.push([program, ...args]);
    if (program === 'xcrun' && args[0] === 'notarytool') return JSON.stringify({ status: 'Accepted', id: args[2].endsWith('.dmg') ? dmgId : zipId });
    // Stapling attaches the ticket and so changes the DMG bytes.
    if (program === 'xcrun' && args[1] === 'staple') appendFileSync(args[2], 'stapled ticket');
    return '';
  };
  const read = () => JSON.parse(readFileSync(join(output, 'build-record.json'), 'utf8'));
  return { output, calls, read, run: (args = [], environment = {}) => notarizeReleaseArtifacts(['--output', output, ...args], { command, environment, log: () => {} }) };
}

test('HS2-Y17V12 maintainer notarization submits both macOS assets, staples the DMG and re-hashes final bytes', ROOT_TEST_OPTIONS, (t) => {
  const f = prepared(t);
  const before = f.read().assets[0].sha256;
  assert.equal(f.run(['--keychain-profile', 'hotsheet-notary']), 0);
  assert.deepEqual(f.calls.map((call) => call.slice(0, 3).join(' ')), ['codesign --verify --strict', 'xcrun notarytool submit', 'xcrun stapler staple', 'xcrun stapler validate', 'spctl --assess --type', 'xcrun notarytool submit']);
  assert.ok(f.calls.filter((call) => call[1] === 'notarytool').every((call) => call.includes('--keychain-profile') && call.includes('hotsheet-notary') && call.includes('--wait')));
  const record = f.read();
  assert.deepEqual(record.notarization, { installer: dmgId, headless: zipId });
  assert.equal(record.verification.checks.notarized, 'passed'); assert.equal(record.verification.checks.stapled, 'passed');
  assert.equal(record.verification.checks.clean_account, 'pending', 'clean-account acceptance still needs its own witness');
  assert.equal(record.status, 'prepared-awaiting-native-acceptance');
  assert.notEqual(record.assets[0].sha256, before);
  assert.deepEqual(record.assets[0], { ...record.assets[0], ...assetDigest(f.output, record.assets[0].name) }, 'the record names the stapled bytes');
  assert.doesNotMatch(readFileSync(join(f.output, 'build-record.json'), 'utf8'), /hotsheet-notary/, 'credentials are never recorded');
  assert.throws(() => f.run(['--keychain-profile', 'hotsheet-notary']), /status is prepared-awaiting-native-acceptance/, 'a second run cannot resubmit');
});

test('HS2-Y17V12 API-key notarization reads only resolved variables', ROOT_TEST_OPTIONS, (t) => {
  const f = prepared(t);
  assert.throws(() => f.run([], { APPLE_API_KEY: 'op://Vault/Item/key', APPLE_API_ISSUER: 'synthetic', APPLE_API_KEY_PATH: 'synthetic.p8' }), /op run/);
  assert.throws(() => f.run([], {}), /keychain-profile/);
  assert.deepEqual(f.calls, [], 'no tool runs without credentials');
  assert.equal(f.run([], { APPLE_API_KEY: 'synthetic-key', APPLE_API_ISSUER: 'synthetic-issuer', APPLE_API_KEY_PATH: 'synthetic.p8' }), 0);
  assert.ok(f.calls[1].includes('--key-id'));
});

test('HS2-Y17V12 notarization refuses unsigned, altered or rejected candidates without recording success', ROOT_TEST_OPTIONS, (t) => {
  assert.throws(() => prepared(t, { signing: 'unsigned', status: 'prepared-unsigned-local-verification' }).run(['--keychain-profile', 'p']), /not Developer ID signed/);
  assert.throws(() => prepared(t, { target: 'linux-x86_64' }).run(['--keychain-profile', 'p']), /macOS build record only/);
  const altered = prepared(t);
  appendFileSync(join(altered.output, 'hotsheet2-2.0.0-beta.1-macos-arm64-headless.zip'), 'tampered');
  assert.throws(() => altered.run(['--keychain-profile', 'p']), /changed since it was built/);
  assert.deepEqual(altered.calls, []);
  const rejected = prepared(t);
  const record = readFileSync(join(rejected.output, 'build-record.json'), 'utf8');
  assert.throws(() => notarizeReleaseArtifacts(['--output', rejected.output, '--keychain-profile', 'p'], { command: (program, args) => (program === 'xcrun' && args[0] === 'notarytool' ? JSON.stringify({ status: 'Invalid', id: dmgId }) : ''), environment: {}, log: () => {} }), /not accepted/);
  assert.equal(readFileSync(join(rejected.output, 'build-record.json'), 'utf8'), record, 'a rejected submission leaves the record untouched');
  assert.throws(() => notarizeReleaseArtifacts(['--keychain-profile', 'p']), /Usage/);
});
