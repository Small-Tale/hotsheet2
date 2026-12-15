import assert from 'node:assert/strict';
import { existsSync, unlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { assembleReleaseAssets } from './release-assemble.mjs';
import { releaseAssetFixture, syntheticSigner } from './release-artifact-test-fixture.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-Y17V12 assembly signs only a complete reviewed native set and preserves prior output', ROOT_TEST_OPTIONS, (t) => {
  const f = releaseAssetFixture(t);
  for (const name of ['release-manifest.json', 'release-signing-key.asc', 'SHA256SUMS', 'SHA256SUMS.asc']) unlinkSync(join(f.directory, name));
  const run = (proof, fingerprint = 'A'.repeat(40)) => assembleReleaseAssets(f.directory, f.manifest.version, f.manifest.source_sha, proof, fingerprint, { command: (program, args, options) => {
    if (args.includes('--export')) return '-----BEGIN PGP PUBLIC KEY BLOCK-----\nSynthetic\n-----END PGP PUBLIC KEY BLOCK-----\n';
    if (args.includes('--detach-sign')) { writeFileSync(args[args.indexOf('--output') + 1], 'Synthetic signature'); return ''; }
    return syntheticSigner(program, args, options);
  } });
  assert.throws(() => run(f.manifest.verification, ''), /fingerprint/);
  const incomplete = structuredClone(f.manifest.verification); incomplete['windows-arm64'].checks.authenticode = 'pending';
  assert.throws(() => run(incomplete), /authenticode/);
  assert.equal(existsSync(join(f.directory, 'release-manifest.json')), false, 'refusal precedes mutation');
  assert.equal(run(f.manifest.verification).length, 19);
  assert.throws(() => run(f.manifest.verification), /Preserve any prior signed set/);
});
