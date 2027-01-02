import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync, unlinkSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { assembleReleaseAssets } from './release-assemble.mjs';
import { releaseAssetFixture } from './release-artifact-test-fixture.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-Y17V12 assembly writes plain SHA-256 sums for only a complete reviewed set and preserves prior output', ROOT_TEST_OPTIONS, (t) => {
  const f = releaseAssetFixture(t);
  for (const name of ['release-manifest.json', 'SHA256SUMS']) unlinkSync(join(f.directory, name));
  const run = (proof) => assembleReleaseAssets(f.directory, f.manifest.version, f.manifest.source_sha, proof, f.targets);
  const incomplete = structuredClone(f.manifest.verification); incomplete['macos-arm64'].checks.notarized = 'pending';
  assert.throws(() => run(incomplete), /notarized/);
  assert.equal(existsSync(join(f.directory, 'release-manifest.json')), false, 'refusal precedes mutation');
  assert.equal(run(f.manifest.verification).length, 11);
  assert.deepEqual(readdirSync(f.directory).filter((name) => name.endsWith('.asc')), [], 'no signature or key files');
  // Any standard tool recomputes the same sums (`shasum -a 256 -c SHA256SUMS`).
  for (const line of readFileSync(join(f.directory, 'SHA256SUMS'), 'utf8').trim().split('\n')) assert.match(line, /^[a-f0-9]{64} {2}[A-Za-z0-9._-]+$/);
  assert.throws(() => run(f.manifest.verification), /Preserve any prior assembled set/);
});
