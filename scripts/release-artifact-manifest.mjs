// HS2-Y17V12: only complete, verified native packages may enter a public release draft.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { closeSync, constants, fstatSync, lstatSync, mkdtempSync, openSync, readFileSync, readSync, readdirSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { CORE_TARGETS } from './platform-matrix.mjs';
import { releaseVersion } from './release-version.mjs';

export function expectedReleaseAssets(version) {
  releaseVersion(version);
  return CORE_TARGETS.flatMap(({ target, os }) => {
    const prefix = `hotsheet2-${version}-${target}`;
    return [
      { name: `${prefix}.${os === 'macos' ? 'dmg' : os === 'windows' ? 'exe' : 'AppImage'}`, target, role: 'installer' },
      { name: `${prefix}-headless.${os === 'linux' ? 'tar.gz' : 'zip'}`, target, role: 'headless' },
      { name: `${prefix}-licenses.json`, target, role: 'licenses' },
    ];
  });
}

export function assetDigest(directory, name) {
  if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name)) throw new Error('Asset names must be plain basenames.');
  const path = resolve(directory, name);
  const stat = lstatSync(path);
  if (!stat.isFile() || stat.isSymbolicLink() || realpathSync(path) !== resolve(realpathSync(directory), name)) throw new Error(`${name}: assets must be regular files inside the verified directory.`);
  if (!stat.size) throw new Error(`${name}: empty release asset`);
  const fd = openSync(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
  try {
    const opened = fstatSync(fd);
    if (!opened.isFile() || opened.ino !== stat.ino || opened.dev !== stat.dev) throw new Error(`${name}: asset changed while opening`);
    const hash = createHash('sha256');
    const buffer = Buffer.alloc(1024 * 1024);
    let length;
    while ((length = readSync(fd, buffer, 0, buffer.length, null)) > 0) hash.update(buffer.subarray(0, length));
    const after = fstatSync(fd);
    if (after.size !== stat.size || after.mtimeMs !== stat.mtimeMs) throw new Error(`${name}: asset changed while hashing`);
    return { name, size: stat.size, sha256: hash.digest('hex') };
  } finally { closeSync(fd); }
}

/** Validate metadata before reading any artifact path; hashes bind the final signed bytes. */
export function releaseManifestProblems(manifest, version, sha) {
  const expected = expectedReleaseAssets(version);
  const problems = [];
  if (!/^[a-f0-9]{40}$/.test(sha ?? '') || manifest?.schema !== 1 || manifest.version !== version || manifest.source_sha !== sha || manifest.tag !== `v${version}`) problems.push('manifest identity does not match the release candidate');
  if (!Array.isArray(manifest?.assets) || manifest.assets.length !== expected.length) problems.push('manifest must contain exactly the expected installers, headless archives and license inventories');
  for (const asset of expected) {
    const matches = manifest?.assets?.filter?.((entry) => entry.name === asset.name) ?? [];
    if (matches.length !== 1) { problems.push(`${asset.name}: missing or duplicate`); continue; }
    const [entry] = matches;
    if (entry.target !== asset.target || entry.role !== asset.role || !/^[a-f0-9]{64}$/.test(entry.sha256 ?? '') || !Number.isSafeInteger(entry.size) || entry.size < 1) problems.push(`${asset.name}: invalid asset metadata`);
  }
  for (const { target, os } of CORE_TARGETS) {
    const proof = manifest?.verification?.[target];
    const checks = ['architecture', 'runtime_version', 'sidecar_startup', 'clean_install', 'upgrade', 'licenses'];
    if (os === 'macos') checks.push('developer_id', 'notarized', 'stapled', 'clean_account');
    if (os === 'windows') checks.push('authenticode', 'webview2');
    if (os === 'linux') checks.push('supported_baseline', 'signed_checksums');
    if (proof?.source_sha !== sha || proof?.version !== version) problems.push(`${target}: verification is not bound to this candidate`);
    for (const check of checks) if (proof?.checks?.[check] !== 'passed') problems.push(`${target}: ${check} has not passed`);
    if (!Array.isArray(proof?.evidence) || !proof.evidence.length || proof.evidence.some((value) => typeof value !== 'string' || !value.trim())) problems.push(`${target}: missing verification evidence references`);
  }
  return problems;
}

/** This validates recorded native acceptance; it never manufactures signing/install evidence. */
export function verifyReleaseAssets(directory, version, sha, { checksumFingerprint, command = execFileSync } = {}) {
  const manifest = JSON.parse(readFileSync(resolve(directory, 'release-manifest.json'), 'utf8'));
  const problems = releaseManifestProblems(manifest, version, sha);
  if (problems.length) throw new Error(`Release artifacts are not ready:\n${problems.join('\n')}`);
  const expected = expectedReleaseAssets(version);
  const allowed = new Set([...expected.map((asset) => asset.name), 'release-manifest.json', 'release-signing-key.asc', 'SHA256SUMS', 'SHA256SUMS.asc']);
  for (const name of readdirSync(directory)) if (!allowed.has(name)) throw new Error(`Unexpected file in release asset directory: ${name}`);
  const verified = expected.map(({ name }) => {
    const actual = assetDigest(directory, name);
    const entry = manifest.assets.find((asset) => asset.name === name);
    if (entry.sha256 !== actual.sha256 || entry.size !== actual.size) throw new Error(`${name}: final bytes differ from the manifest`);
    return actual;
  });
  verified.push(assetDigest(directory, 'release-manifest.json'));
  verified.push(assetDigest(directory, 'release-signing-key.asc'));
  const checksums = verified.map(({ name, sha256 }) => `${sha256}  ${name}`).sort().join('\n') + '\n';
  if (readFileSync(resolve(directory, 'SHA256SUMS'), 'utf8') !== checksums) throw new Error('SHA256SUMS does not match the exact final asset set.');
  verified.push(assetDigest(directory, 'SHA256SUMS'));
  verified.push(assetDigest(directory, 'SHA256SUMS.asc'));
  if (!/^(?:[A-Fa-f0-9]{40}|[A-Fa-f0-9]{64})$/.test(checksumFingerprint ?? '')) throw new Error('Configure the approved public checksum-signing fingerprint in release.json before publication.');
  const home = mkdtempSync(join(tmpdir(), 'hs2-release-signature-'));
  try {
    const options = { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1024 * 1024 };
    command('gpg', ['--homedir', home, '--batch', '--no-auto-key-retrieve', '--import', resolve(directory, 'release-signing-key.asc')], options);
    const status = command('gpg', ['--homedir', home, '--batch', '--no-auto-key-retrieve', '--status-fd', '1', '--verify', resolve(directory, 'SHA256SUMS.asc'), resolve(directory, 'SHA256SUMS')], options);
    // GPG appends the primary fingerprint when a signing subkey made the signature.
    const fingerprints = status.split(/\r?\n/).filter((line) => line.startsWith('[GNUPG:] VALIDSIG ')).map((line) => {
      const fields = line.trim().split(/\s+/).slice(2);
      return (fields.length === 10 ? fields[9] : fields[0]).toUpperCase();
    });
    if (fingerprints.length !== 1 || fingerprints[0] !== checksumFingerprint.toUpperCase()) throw new Error('Checksum signature does not match the approved release signing fingerprint.');
  } finally { rmSync(home, { recursive: true, force: true }); }
  return verified;
}
