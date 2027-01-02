// HS2-Y17V12: only complete, verified native packages may enter a public release draft.
import { createHash } from 'node:crypto';
import { closeSync, constants, fstatSync, lstatSync, openSync, readFileSync, readSync, readdirSync, realpathSync } from 'node:fs';
import { resolve } from 'node:path';
import { CORE_TARGETS } from './platform-matrix.mjs';
import { acceptanceChecks } from './release-native.mjs';
import { releaseVersion } from './release-version.mjs';

/** Files every release carries beside the per-target assets: plain SHA-256, no signer (HS2-Y17V12). */
export const RELEASE_METADATA_FILES = Object.freeze(['release-manifest.json', 'SHA256SUMS']);

/**
 * The distributed target set is `release.json` `targets`, a subset of the platform matrix.
 * The 2.0 beta leaves Windows out until signing is ready (HS2-Y17V12 decision, 2026-12-31);
 * the pre-tag Platforms admission still tests all five targets.
 */
export function releaseTargets(config) {
  const ids = config?.targets;
  if (!Array.isArray(ids) || !ids.length || new Set(ids).size !== ids.length) throw new Error('release.json targets must list each distributed target once.');
  return ids.map((id) => {
    const target = CORE_TARGETS.find((entry) => entry.target === id);
    if (!target) throw new Error(`release.json names an unsupported release target: ${id}`);
    return target;
  });
}

export function expectedReleaseAssets(version, targets) {
  releaseVersion(version);
  if (!Array.isArray(targets) || !targets.length) throw new Error('Expected release assets need the configured target set.');
  return targets.flatMap(({ target, os }) => {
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
export function releaseManifestProblems(manifest, version, sha, targets) {
  const expected = expectedReleaseAssets(version, targets);
  const problems = [];
  if (!/^[a-f0-9]{40}$/.test(sha ?? '') || manifest?.schema !== 1 || manifest.version !== version || manifest.source_sha !== sha || manifest.tag !== `v${version}`) problems.push('manifest identity does not match the release candidate');
  if (!Array.isArray(manifest?.assets) || manifest.assets.length !== expected.length) problems.push('manifest must contain exactly the expected installers, headless archives and license inventories');
  for (const asset of expected) {
    const matches = manifest?.assets?.filter?.((entry) => entry.name === asset.name) ?? [];
    if (matches.length !== 1) { problems.push(`${asset.name}: missing or duplicate`); continue; }
    const [entry] = matches;
    if (entry.target !== asset.target || entry.role !== asset.role || !/^[a-f0-9]{64}$/.test(entry.sha256 ?? '') || !Number.isSafeInteger(entry.size) || entry.size < 1) problems.push(`${asset.name}: invalid asset metadata`);
  }
  const configured = new Set(targets.map(({ target }) => target));
  for (const target of Object.keys(manifest?.verification ?? {})) if (!configured.has(target)) problems.push(`${target}: verification names a target outside this release`);
  for (const { target, os } of targets) {
    const proof = manifest?.verification?.[target];
    const checks = acceptanceChecks(os);
    if (proof?.source_sha !== sha || proof?.version !== version) problems.push(`${target}: verification is not bound to this candidate`);
    for (const check of checks) if (proof?.checks?.[check] !== 'passed') problems.push(`${target}: ${check} has not passed`);
    if (!Array.isArray(proof?.evidence) || !proof.evidence.length || proof.evidence.some((value) => typeof value !== 'string' || !value.trim())) problems.push(`${target}: missing verification evidence references`);
  }
  return problems;
}

/** This validates recorded native acceptance; it never manufactures signing/install evidence. */
export function sha256Sums(entries) {
  return entries.map(({ name, sha256 }) => `${sha256}  ${name}`).sort().join('\n') + '\n';
}

export function verifyReleaseAssets(directory, version, sha, targets) {
  const manifest = JSON.parse(readFileSync(resolve(directory, 'release-manifest.json'), 'utf8'));
  const problems = releaseManifestProblems(manifest, version, sha, targets);
  if (problems.length) throw new Error(`Release artifacts are not ready:\n${problems.join('\n')}`);
  const expected = expectedReleaseAssets(version, targets);
  const allowed = new Set([...expected.map((asset) => asset.name), ...RELEASE_METADATA_FILES]);
  for (const name of readdirSync(directory)) if (!allowed.has(name)) throw new Error(`Unexpected file in release asset directory: ${name}`);
  const verified = expected.map(({ name }) => {
    const actual = assetDigest(directory, name);
    const entry = manifest.assets.find((asset) => asset.name === name);
    if (entry.sha256 !== actual.sha256 || entry.size !== actual.size) throw new Error(`${name}: final bytes differ from the manifest`);
    return actual;
  });
  verified.push(assetDigest(directory, 'release-manifest.json'));
  if (readFileSync(resolve(directory, 'SHA256SUMS'), 'utf8') !== sha256Sums(verified)) throw new Error('SHA256SUMS does not match the exact final asset set.');
  verified.push(assetDigest(directory, 'SHA256SUMS'));
  return verified;
}
