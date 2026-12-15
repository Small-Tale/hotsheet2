#!/usr/bin/env node
// HS2-Y17V12: finalize one reviewed five-target set after native acceptance.
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assetDigest, expectedReleaseAssets, releaseManifestProblems, verifyReleaseAssets } from './release-artifact-manifest.mjs';

export function assembleReleaseAssets(directory, version, sha, verification, fingerprint, { command = execFileSync } = {}) {
  if (!/^(?:[A-Fa-f0-9]{40}|[A-Fa-f0-9]{64})$/.test(fingerprint ?? '')) throw new Error('Configure the approved checksum signing fingerprint first.');
  const expected = expectedReleaseAssets(version);
  const names = new Set(expected.map((asset) => asset.name));
  if (readdirSync(directory).some((name) => !names.has(name))) throw new Error('Assembly requires a new directory containing only the fifteen prepared assets. Preserve any prior signed set.');
  const assets = expected.map((asset) => ({ ...asset, ...assetDigest(directory, asset.name) }));
  const manifest = { schema: 1, version, tag: `v${version}`, source_sha: sha, assets, verification };
  const problems = releaseManifestProblems(manifest, version, sha);
  if (problems.length) throw new Error(`Native acceptance is incomplete:\n${problems.join('\n')}`);
  const settings = { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 2 * 1024 * 1024 };
  const publicKey = command('gpg', ['--batch', '--armor', '--export', fingerprint], settings);
  if (!publicKey.includes('-----BEGIN PGP PUBLIC KEY BLOCK-----') || publicKey.includes('PRIVATE KEY')) throw new Error('The selected public signing key could not be exported.');
  writeFileSync(resolve(directory, 'release-manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`, { flag: 'wx' });
  writeFileSync(resolve(directory, 'release-signing-key.asc'), publicKey, { flag: 'wx' });
  const checksums = [...assets, assetDigest(directory, 'release-manifest.json'), assetDigest(directory, 'release-signing-key.asc')].map(({ name, sha256 }) => `${sha256}  ${name}`).sort().join('\n') + '\n';
  writeFileSync(resolve(directory, 'SHA256SUMS'), checksums, { flag: 'wx' });
  command('gpg', ['--local-user', fingerprint, '--armor', '--detach-sign', '--output', resolve(directory, 'SHA256SUMS.asc'), resolve(directory, 'SHA256SUMS')], { stdio: 'inherit' });
  return verifyReleaseAssets(directory, version, sha, { checksumFingerprint: fingerprint, command });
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
  const assets = assembleReleaseAssets(resolve(root, options['--directory']), options['--version'], options['--sha'], verification, config.checksumSigningFingerprint);
  console.log(`Verified ${assets.length} final release files. No tag or release was published.`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { assembleMain(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
