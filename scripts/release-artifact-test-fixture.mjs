// Synthetic packages and acceptance records: never native release evidence.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { assetDigest, expectedReleaseAssets, releaseTargets, sha256Sums } from './release-artifact-manifest.mjs';
import { acceptanceChecks } from './release-native.mjs';

/** The checked-in release set, so the fixtures follow release.json (HS2-Y17V12). */
export const RELEASE_CONFIG = JSON.parse(readFileSync(new URL('../release.json', import.meta.url), 'utf8'));
export const RELEASE_TARGETS = releaseTargets(RELEASE_CONFIG);

export function releaseAssetFixture(t, { version = '2.0.0-beta.1', sha = 'a'.repeat(40), targets = RELEASE_TARGETS } = {}) {
  const directory = mkdtempSync(join(tmpdir(), 'hs2-release-assets-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const assets = expectedReleaseAssets(version, targets).map((asset) => {
    writeFileSync(join(directory, asset.name), `Synthetic ${asset.target} ${asset.role}\n`);
    return { ...asset, ...assetDigest(directory, asset.name) };
  });
  const manifest = { schema: 1, version, tag: `v${version}`, source_sha: sha, assets, verification: Object.fromEntries(targets.map(({ target, os }) => [target, { version, source_sha: sha, checks: Object.fromEntries(acceptanceChecks(os).map((name) => [name, 'passed'])), evidence: ['synthetic fixture only'] }])) };
  writeFileSync(join(directory, 'release-manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  const checksums = () => writeFileSync(join(directory, 'SHA256SUMS'), sha256Sums([...assets, assetDigest(directory, 'release-manifest.json')]));
  checksums();
  return { directory, manifest, checksums, targets };
}
