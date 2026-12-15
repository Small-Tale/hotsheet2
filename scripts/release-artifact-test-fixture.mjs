// Synthetic packages and acceptance records: never native release evidence.
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { assetDigest, expectedReleaseAssets } from './release-artifact-manifest.mjs';
import { CORE_TARGETS } from './platform-matrix.mjs';

const allChecks = ['architecture', 'runtime_version', 'sidecar_startup', 'clean_install', 'upgrade', 'licenses', 'developer_id', 'notarized', 'stapled', 'clean_account', 'authenticode', 'webview2', 'supported_baseline', 'signed_checksums'];
export function releaseAssetFixture(t, { version = '2.0.0-beta.1', sha = 'a'.repeat(40) } = {}) {
  const directory = mkdtempSync(join(tmpdir(), 'hs2-release-assets-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const assets = expectedReleaseAssets(version).map((asset) => {
    writeFileSync(join(directory, asset.name), `Synthetic ${asset.target} ${asset.role}\n`);
    return { ...asset, ...assetDigest(directory, asset.name) };
  });
  const manifest = { schema: 1, version, tag: `v${version}`, source_sha: sha, assets, verification: Object.fromEntries(CORE_TARGETS.map(({ target }) => [target, { version, source_sha: sha, checks: Object.fromEntries(allChecks.map((name) => [name, 'passed'])), evidence: ['synthetic fixture only'] }])) };
  writeFileSync(join(directory, 'release-manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  writeFileSync(join(directory, 'release-signing-key.asc'), 'Synthetic public key\n');
  const checksums = () => writeFileSync(join(directory, 'SHA256SUMS'), [...assets, assetDigest(directory, 'release-manifest.json'), assetDigest(directory, 'release-signing-key.asc')].map(({ name, sha256 }) => `${sha256}  ${name}`).sort().join('\n') + '\n');
  checksums();
  writeFileSync(join(directory, 'SHA256SUMS.asc'), 'Synthetic detached signature\n');
  return { directory, manifest, checksums };
}
export const syntheticSigner = (program, args) => {
  assert.equal(program, 'gpg');
  assert.ok(args.includes('--no-auto-key-retrieve'));
  return args.includes('--verify') ? `[GNUPG:] VALIDSIG ${'A'.repeat(40)} 2026-12-15 1 0 4 0 22 8 00 ${'A'.repeat(40)}\n` : '';
};
