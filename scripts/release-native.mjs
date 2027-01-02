// HS2-Y17V12: native packaging rules shared by preparation and synthetic tests.
import { CORE_TARGETS } from './platform-matrix.mjs';
import { releaseVersion } from './release-version.mjs';

export const APPLE_RELEASE_IDENTITY = 'Developer ID Application: Small Tale, Inc. (5S45RN2WP9)';

export function verifyAppleDeveloperId(path, run) {
  // HS2-5KDGMJ: without the leading equals, codesign reads a requirement file.
  run('codesign', ['--verify', '--strict', '-R=anchor apple generic and certificate leaf[subject.OU] = "5S45RN2WP9" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists', path], { stdio: 'inherit' });
}

export function nativePrepareInvocation(platform = process.platform, environment = process.env, node = process.execPath) {
  const args = ['run', 'desktop:prepare'];
  if (platform !== 'win32') return { file: 'npm', args };
  if (environment.npm_execpath?.toLowerCase().endsWith('.js')) return { file: node, args: [environment.npm_execpath, ...args] };
  return { file: environment.ComSpec || 'cmd.exe', args: ['/d', '/s', '/c', 'npm.cmd run desktop:prepare'] };
}

/**
 * HS2-Y17V12 decision (2026-12-31): the build signs; the maintainer notarizes at release time.
 * Credentials come from a notarytool keychain profile or the App Store Connect API key
 * variables (for example injected by `op run`); neither is ever written to the build record.
 */
export function notaryCredentials(environment, keychainProfile) {
  if (keychainProfile) {
    if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(keychainProfile)) throw new Error('Keychain profile names are plain identifiers.');
    return ['--keychain-profile', keychainProfile];
  }
  const names = ['APPLE_API_KEY', 'APPLE_API_ISSUER', 'APPLE_API_KEY_PATH'];
  if (!names.every((name) => environment[name]?.trim())) throw new Error('Supply --keychain-profile <name> or the APPLE_API_KEY, APPLE_API_ISSUER and APPLE_API_KEY_PATH notarization variables.');
  if (names.some((name) => environment[name].startsWith('op://'))) throw new Error('Unresolved 1Password references; run this command through op run.');
  return ['--key', environment.APPLE_API_KEY_PATH, '--key-id', environment.APPLE_API_KEY, '--issuer', environment.APPLE_API_ISSUER];
}

export function notarizeSubmission(path, credentials, run) {
  const result = JSON.parse(run('xcrun', ['notarytool', 'submit', path, ...credentials, '--wait', '--output-format', 'json']));
  if (result.status !== 'Accepted' || typeof result.id !== 'string' || !/^[a-f0-9-]{36}$/i.test(result.id)) throw new Error(`${path} was not accepted by Apple notarization.`);
  return result.id;
}

export function notarizeReleaseDmg(path, credentials, run) {
  // Tauri signs the DMG container; the final DMG needs its own notarization ticket.
  const id = notarizeSubmission(path, credentials, run);
  run('xcrun', ['stapler', 'staple', path], { stdio: 'inherit' });
  run('xcrun', ['stapler', 'validate', path], { stdio: 'inherit' });
  return id;
}

/** Per-target acceptance checks. Linux checksums are plain SHA-256 for the beta (no signer). */
export function acceptanceChecks(os) {
  const checks = ['architecture', 'runtime_version', 'sidecar_startup', 'clean_install', 'upgrade', 'licenses'];
  if (os === 'macos') checks.push('developer_id', 'notarized', 'stapled', 'clean_account');
  if (os === 'windows') checks.push('authenticode', 'webview2');
  if (os === 'linux') checks.push('supported_baseline');
  return checks;
}

export function nativeReleasePlan(version, { platform = process.platform, arch = process.arch, environment = process.env, config = {}, unsigned = false } = {}) {
  const parsed = releaseVersion(version);
  const os = { darwin: 'macos', win32: 'windows', linux: 'linux' }[platform];
  const architecture = arch === 'x64' ? 'x86_64' : arch;
  const target = CORE_TARGETS.find((entry) => entry.os === os && entry.arch === architecture);
  if (!target) throw new Error('Release packages must be built on one of the five supported native targets.');
  // An unsigned macOS build is a local layout/version candidate only; assembly refuses it
  // because developer_id stays pending. Notarization is a separate maintainer step.
  if (os === 'macos' && !unsigned && environment.APPLE_SIGNING_IDENTITY !== APPLE_RELEASE_IDENTITY) throw new Error('Select the local Small Tale Inc. Developer ID Application identity before packaging, or pass --unsigned for a local verification build.');
  if (os === 'windows' && !/^[A-Fa-f0-9]{40}$/.test(config.windowsCertificateThumbprint ?? '')) throw new Error('Windows signing is not configured. Supply the approved certificate thumbprint before preparing public installers.');
  // NSIS derives its four-part numeric file version from numeric SemVer build metadata.
  // Keep the beta prerelease for installer upgrade comparison; macOS short versions stay numeric.
  const tauriVersion = os === 'macos' ? parsed.base : os === 'windows' ? `${parsed.version}+${parsed.beta ?? 999}` : parsed.version;
  return { ...target, ...parsed, platform, nodeArch: arch, signed: os === 'macos' ? !unsigned : os === 'windows', extension: os === 'windows' ? '.exe' : '', bundle: os === 'macos' ? 'dmg' : os === 'windows' ? 'nsis' : 'appimage', tauriVersion };
}

/** Inspect file headers without loading or executing the binary. */
export function binaryArchitecture(bytes) {
  if (!Buffer.isBuffer(bytes) || bytes.length < 64) throw new Error('Native executable header is truncated.');
  if (bytes.readUInt32LE(0) === 0xfeedfacf) {
    const machine = bytes.readUInt32LE(4);
    if (machine === 0x100000c) return { os: 'macos', arch: 'arm64' };
    if (machine === 0x1000007) return { os: 'macos', arch: 'x86_64' };
  }
  if (bytes.subarray(0, 4).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46])) && bytes[4] === 2 && bytes[5] === 1) {
    const machine = bytes.readUInt16LE(18);
    if (machine === 183) return { os: 'linux', arch: 'arm64' };
    if (machine === 62) return { os: 'linux', arch: 'x86_64' };
  }
  if (bytes.toString('ascii', 0, 2) === 'MZ') {
    const offset = bytes.readUInt32LE(60);
    if (offset + 6 <= bytes.length && bytes.toString('ascii', offset, offset + 4) === 'PE\0\0') {
      const machine = bytes.readUInt16LE(offset + 4);
      if (machine === 0xaa64) return { os: 'windows', arch: 'arm64' };
      if (machine === 0x8664) return { os: 'windows', arch: 'x86_64' };
    }
  }
  throw new Error('Unsupported or malformed native executable architecture.');
}

export function nativeAcceptanceTemplate(plan, sha) {
  return { source_sha: sha, version: plan.version, checks: Object.fromEntries(acceptanceChecks(plan.os).map((name) => [name, 'pending'])), evidence: [] };
}
