#!/usr/bin/env node
// HS2-Y17V12: finalize one reviewed release set after native acceptance.
// Beta decision (2026-12-31): the configured targets only, with plain SHA-256 checksums.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assetDigest, expectedReleaseAssets, releaseManifestProblems, releaseTargets, sha256Sums, verifyReleaseAssets } from './release-artifact-manifest.mjs';

export function assembleReleaseAssets(directory, version, sha, verification, targets) {
  const expected = expectedReleaseAssets(version, targets);
  const names = new Set(expected.map((asset) => asset.name));
  if (readdirSync(directory).some((name) => !names.has(name))) throw new Error(`Assembly requires a new directory containing only the ${expected.length} prepared assets. Preserve any prior assembled set.`);
  const assets = expected.map((asset) => ({ ...asset, ...assetDigest(directory, asset.name) }));
  const manifest = { schema: 1, version, tag: `v${version}`, source_sha: sha, assets, verification };
  const problems = releaseManifestProblems(manifest, version, sha, targets);
  if (problems.length) throw new Error(`Native acceptance is incomplete:\n${problems.join('\n')}`);
  writeFileSync(resolve(directory, 'release-manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`, { flag: 'wx' });
  writeFileSync(resolve(directory, 'SHA256SUMS'), sha256Sums([...assets, assetDigest(directory, 'release-manifest.json')]), { flag: 'wx' });
  return verifyReleaseAssets(directory, version, sha, targets);
}

export function assembleMain(argv, root = process.cwd()) {
  const options = {};
  for (let index = 0; index < argv.length; index += 2) {
    const key = argv[index];
    if (!['--directory', '--version', '--sha', '--verification'].includes(key) || options[key] || !argv[index + 1] || argv[index + 1].startsWith('--')) throw new Error('Usage: release-assemble.mjs --directory <prepared-assets> --version <version> --sha <full-sha> --verification <reviewed-native-evidence.json>');
    options[key] = argv[index + 1];
  }
  if (!options['--directory'] || !options['--verification']) throw new Error('Prepared assets and reviewed native verification are required.');
  const config = JSON.parse(readFileSync(resolve(root, 'release.json'), 'utf8'));
  const verification = JSON.parse(readFileSync(resolve(root, options['--verification']), 'utf8'));
  const assets = assembleReleaseAssets(resolve(root, options['--directory']), options['--version'], options['--sha'], verification, releaseTargets(config));
  console.log(`Verified ${assets.length} final release files. No tag or release was published.`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { assembleMain(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
