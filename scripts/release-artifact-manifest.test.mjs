import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { releaseAssetFixture as fixture, syntheticSigner as signer } from './release-artifact-test-fixture.mjs';
import { assetDigest, releaseManifestProblems, verifyReleaseAssets } from './release-artifact-manifest.mjs';
import { CORE_TARGETS } from './platform-matrix.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const version = '2.0.0-beta.1';
const sha = 'a'.repeat(40);
const fingerprint = 'A'.repeat(40);

test('HS2-Y17V12 complete final-byte manifest verifies only the approved checksum signer', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  assert.deepEqual(releaseManifestProblems(f.manifest, version, sha), []);
  assert.equal(verifyReleaseAssets(f.directory, version, sha, { checksumFingerprint: fingerprint, command: signer }).length, 19);
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, { command: signer }), /approved public checksum/);
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, { checksumFingerprint: 'B'.repeat(40), command: signer }), /does not match/);
});

test('HS2-Y17V12 missing native acceptance, wrong candidate and duplicate assets refuse', ROOT_TEST_OPTIONS, (t) => {
  const { manifest } = fixture(t);
  assert.ok(releaseManifestProblems(manifest, version, 'b'.repeat(40)).length);
  for (const { target } of CORE_TARGETS) {
    const changed = structuredClone(manifest);
    changed.verification[target].checks.clean_install = 'pending';
    assert.ok(releaseManifestProblems(changed, version, sha).some((reason) => reason.includes(`${target}: clean_install`)));
  }
  const unsigned = structuredClone(manifest);
  unsigned.verification['windows-arm64'].checks.authenticode = 'unavailable';
  assert.ok(releaseManifestProblems(unsigned, version, sha).some((reason) => reason.includes('authenticode')));
  const duplicate = structuredClone(manifest);
  duplicate.assets[1] = duplicate.assets[0];
  assert.ok(releaseManifestProblems(duplicate, version, sha).some((reason) => reason.includes('duplicate')));
});

test('HS2-Y17V12 changed bytes, unexpected files and traversal cannot enter a release', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  assert.throws(() => assetDigest(f.directory, '../elsewhere'), /basenames/);
  writeFileSync(join(f.directory, f.manifest.assets[0].name), 'Changed after signing');
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, { checksumFingerprint: fingerprint, command: signer }), /final bytes differ/);
  writeFileSync(join(f.directory, 'unexpected.txt'), 'Synthetic');
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, { checksumFingerprint: fingerprint, command: signer }), /Unexpected file/);
});

test('HS2-Y17V12 symlink assets are rejected before hashing outside bytes', { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' ? 'Windows symlink privilege is not assumed' : false }, (t) => {
  const f = fixture(t);
  symlinkSync(join(f.directory, f.manifest.assets[0].name), join(f.directory, 'linked.bin'));
  assert.throws(() => assetDigest(f.directory, 'linked.bin'), /regular files/);
});

const gpgAvailable = spawnSync('gpg', ['--version'], { stdio: 'ignore' }).status === 0;
test('HS2-Y17V12 real isolated GPG signature accepts intact checksums and rejects corruption', { ...ROOT_TEST_OPTIONS, skip: gpgAvailable ? false : 'GPG is unavailable; pure signer controls still run' }, (t) => {
  const f = fixture(t);
  const home = mkdtempSync(join(tmpdir(), 'hs2-release-test-key-'));
  t.after(() => {
    spawnSync('gpgconf', ['--homedir', home, '--kill', 'gpg-agent'], { stdio: 'ignore' });
    rmSync(home, { recursive: true, force: true });
  });
  const gpg = (...args) => execFileSync('gpg', ['--homedir', home, '--batch', '--pinentry-mode', 'loopback', '--passphrase', '', ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  gpg('--quick-generate-key', 'Synthetic Release <release@example.invalid>', 'ed25519', 'sign', '1d');
  const key = gpg('--with-colons', '--list-keys').split('\n').find((line) => line.startsWith('fpr:')).split(':')[9];
  writeFileSync(join(f.directory, 'release-signing-key.asc'), gpg('--armor', '--export', key));
  f.checksums();
  gpg('--yes', '--armor', '--detach-sign', '--output', join(f.directory, 'SHA256SUMS.asc'), join(f.directory, 'SHA256SUMS'));
  assert.equal(verifyReleaseAssets(f.directory, version, sha, { checksumFingerprint: key }).length, 19);
  const signature = readFileSync(join(f.directory, 'SHA256SUMS.asc'), 'utf8');
  writeFileSync(join(f.directory, 'SHA256SUMS.asc'), signature.replace(/\n\n./, '\n\n!'));
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, { checksumFingerprint: key }));
});
