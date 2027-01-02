#!/usr/bin/env node
// HS2-Y17V12 decision (2026-12-31): "build now, notarize later". The maintainer runs this on the
// producing Mac at release time, after `release:artifacts` has Developer ID-signed the macOS
// candidate. It submits the final DMG and headless ZIP, staples the DMG, re-hashes the final
// bytes and records only the checks it performed. It never tags, uploads or publishes.
import { execFileSync } from 'node:child_process';
import { readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assetDigest } from './release-artifact-manifest.mjs';
import { notarizeReleaseDmg, notarizeSubmission, notaryCredentials } from './release-native.mjs';

const USAGE = 'Usage: release-notarize.mjs --output <prepared-macos-directory> [--keychain-profile <notarytool-profile>]';

export function notarizeReleaseArtifacts(argv, { command = execFileSync, environment = process.env, log = console.log } = {}) {
  const options = {};
  for (let index = 0; index < argv.length; index += 2) {
    const key = argv[index];
    if (!['--output', '--keychain-profile'].includes(key) || key in options || !argv[index + 1] || argv[index + 1].startsWith('--')) throw new Error(USAGE);
    options[key] = argv[index + 1];
  }
  if (!options['--output']) throw new Error(USAGE);
  const output = resolve(options['--output']);
  const recordPath = join(output, 'build-record.json');
  const record = JSON.parse(readFileSync(recordPath, 'utf8'));
  if (record.schema !== 1 || !/^macos-/.test(record.target ?? '')) throw new Error('Notarization applies to a prepared macOS build record only.');
  if (record.signing !== 'developer-id') throw new Error('This candidate is not Developer ID signed. Rebuild it with npm run release:artifacts (without --unsigned) before notarizing.');
  if (record.status !== 'prepared-awaiting-notarization') throw new Error(`Build record status is ${record.status}; only a signed candidate awaiting notarization can be submitted.`);
  const credentials = notaryCredentials(environment, options['--keychain-profile']);
  // The bytes must still be exactly what the build recorded before Apple sees them.
  for (const asset of record.assets ?? []) {
    const current = assetDigest(output, asset.name);
    if (current.sha256 !== asset.sha256 || current.size !== asset.size) throw new Error(`${asset.name} changed since it was built; rebuild instead of notarizing altered bytes.`);
  }
  const installer = record.assets.find((asset) => asset.role === 'installer');
  const headless = record.assets.find((asset) => asset.role === 'headless');
  if (!installer?.name.endsWith('.dmg') || !headless?.name.endsWith('.zip')) throw new Error('The build record must name one DMG installer and one ZIP headless archive.');
  const run = (program, args, extra = {}) => command(program, args, { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024, ...extra });
  const dmg = join(output, installer.name);
  run('codesign', ['--verify', '--strict', dmg], { stdio: 'inherit' });
  const dmgSubmission = notarizeReleaseDmg(dmg, credentials, run);
  run('spctl', ['--assess', '--type', 'open', '--context', 'context:primary-signature', '--verbose', dmg], { stdio: 'inherit' });
  // A ZIP cannot be stapled; Gatekeeper finds its signed executables' ticket online.
  const headlessSubmission = notarizeSubmission(join(output, headless.name), credentials, run);
  record.notarization = { installer: dmgSubmission, headless: headlessSubmission };
  record.verification.checks.notarized = 'passed';
  record.verification.checks.stapled = 'passed';
  record.verification.evidence.push(`notarytool Accepted: ${installer.name} ${dmgSubmission}, ${headless.name} ${headlessSubmission}; stapler validate and spctl passed`);
  // Stapling rewrote the DMG: the recorded hashes must describe the final bytes.
  record.assets = record.assets.map((asset) => ({ ...asset, ...assetDigest(output, asset.name) }));
  record.status = 'prepared-awaiting-native-acceptance';
  writeFileSync(`${recordPath}.tmp`, `${JSON.stringify(record, null, 2)}\n`);
  renameSync(`${recordPath}.tmp`, recordPath);
  log(`Notarized and stapled ${installer.name}; recomputed final hashes in build-record.json. No tag or release was published.`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { process.exitCode = notarizeReleaseArtifacts(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
