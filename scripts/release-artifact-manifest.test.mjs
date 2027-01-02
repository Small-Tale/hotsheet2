import assert from 'node:assert/strict';
import { symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { RELEASE_CONFIG, RELEASE_TARGETS, releaseAssetFixture as fixture } from './release-artifact-test-fixture.mjs';
import { assetDigest, expectedReleaseAssets, releaseManifestProblems, releaseTargets, verifyReleaseAssets } from './release-artifact-manifest.mjs';
import { CORE_TARGETS } from './platform-matrix.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const version = '2.0.0-beta.1';
const sha = 'a'.repeat(40);

test('HS2-Y17V12 the beta release set leaves Windows out and keeps macOS arm64 and both Linux targets', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(RELEASE_CONFIG.targets, ['macos-arm64', 'linux-x86_64', 'linux-arm64']);
  assert.equal(RELEASE_CONFIG.checksumSigningFingerprint, undefined, 'beta checksums are plain SHA-256');
  assert.deepEqual(expectedReleaseAssets(version, RELEASE_TARGETS).map((asset) => asset.name), [
    'hotsheet2-2.0.0-beta.1-macos-arm64.dmg', 'hotsheet2-2.0.0-beta.1-macos-arm64-headless.zip', 'hotsheet2-2.0.0-beta.1-macos-arm64-licenses.json',
    'hotsheet2-2.0.0-beta.1-linux-x86_64.AppImage', 'hotsheet2-2.0.0-beta.1-linux-x86_64-headless.tar.gz', 'hotsheet2-2.0.0-beta.1-linux-x86_64-licenses.json',
    'hotsheet2-2.0.0-beta.1-linux-arm64.AppImage', 'hotsheet2-2.0.0-beta.1-linux-arm64-headless.tar.gz', 'hotsheet2-2.0.0-beta.1-linux-arm64-licenses.json',
  ]);
  for (const targets of [undefined, [], ['macos-arm64', 'macos-arm64'], ['macos-x86_64'], 'macos-arm64']) assert.throws(() => releaseTargets({ targets }), /target/);
  assert.equal(releaseTargets({ targets: CORE_TARGETS.map(({ target }) => target) }).length, 5, 'Windows can rejoin by configuration once signed');
  assert.throws(() => expectedReleaseAssets(version), /target set/);
});

test('HS2-Y17V12 complete final-byte manifest verifies against plain SHA256SUMS', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  assert.deepEqual(releaseManifestProblems(f.manifest, version, sha, RELEASE_TARGETS), []);
  assert.deepEqual(verifyReleaseAssets(f.directory, version, sha, RELEASE_TARGETS).map((entry) => entry.name).slice(-2), ['release-manifest.json', 'SHA256SUMS']);
  assert.equal(verifyReleaseAssets(f.directory, version, sha, RELEASE_TARGETS).length, 11);
  writeFileSync(join(f.directory, 'SHA256SUMS'), 'stale\n');
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, RELEASE_TARGETS), /SHA256SUMS does not match/);
});

test('HS2-Y17V12 missing native acceptance, wrong candidate, extra targets and duplicate assets refuse', ROOT_TEST_OPTIONS, (t) => {
  const { manifest } = fixture(t);
  assert.ok(releaseManifestProblems(manifest, version, 'b'.repeat(40), RELEASE_TARGETS).length);
  for (const { target } of RELEASE_TARGETS) {
    const changed = structuredClone(manifest);
    changed.verification[target].checks.clean_install = 'pending';
    assert.ok(releaseManifestProblems(changed, version, sha, RELEASE_TARGETS).some((reason) => reason.includes(`${target}: clean_install`)));
  }
  for (const check of ['developer_id', 'notarized', 'stapled']) {
    const pending = structuredClone(manifest);
    pending.verification['macos-arm64'].checks[check] = 'pending';
    assert.ok(releaseManifestProblems(pending, version, sha, RELEASE_TARGETS).some((reason) => reason.includes(`macos-arm64: ${check}`)), `${check} must pass before assembly`);
  }
  const windows = structuredClone(manifest);
  windows.verification['windows-arm64'] = { version, source_sha: sha, checks: {}, evidence: ['synthetic'] };
  assert.ok(releaseManifestProblems(windows, version, sha, RELEASE_TARGETS).some((reason) => reason.includes('windows-arm64: verification names a target outside this release')));
  const five = releaseTargets({ targets: CORE_TARGETS.map(({ target }) => target) });
  assert.ok(releaseManifestProblems(manifest, version, sha, five).some((reason) => reason.includes('windows-x86_64')), 'a five-target set still requires Windows evidence');
  const duplicate = structuredClone(manifest);
  duplicate.assets[1] = duplicate.assets[0];
  assert.ok(releaseManifestProblems(duplicate, version, sha, RELEASE_TARGETS).some((reason) => reason.includes('duplicate')));
});

test('HS2-Y17V12 changed bytes, unexpected files and traversal cannot enter a release', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  assert.throws(() => assetDigest(f.directory, '../elsewhere'), /basenames/);
  writeFileSync(join(f.directory, f.manifest.assets[0].name), 'Changed after signing');
  assert.throws(() => verifyReleaseAssets(f.directory, version, sha, RELEASE_TARGETS), /final bytes differ/);
  const extra = fixture(t);
  writeFileSync(join(extra.directory, 'SHA256SUMS.asc'), 'Synthetic signature');
  assert.throws(() => verifyReleaseAssets(extra.directory, version, sha, RELEASE_TARGETS), /Unexpected file/);
});

test('HS2-Y17V12 symlink assets are rejected before hashing outside bytes', { ...ROOT_TEST_OPTIONS, skip: process.platform === 'win32' ? 'Windows symlink privilege is not assumed' : false }, (t) => {
  const f = fixture(t);
  symlinkSync(join(f.directory, f.manifest.assets[0].name), join(f.directory, 'linked.bin'));
  assert.throws(() => assetDigest(f.directory, 'linked.bin'), /regular files/);
});
