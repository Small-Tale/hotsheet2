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

export function notarizeReleaseDmg(path, environment, run) {
  // Tauri notarizes the app and signs the DMG; the final DMG needs its own ticket.
  const result = JSON.parse(run('xcrun', ['notarytool', 'submit', path, '--key', environment.APPLE_API_KEY_PATH, '--key-id', environment.APPLE_API_KEY, '--issuer', environment.APPLE_API_ISSUER, '--wait', '--output-format', 'json']));
  if (result.status !== 'Accepted' || typeof result.id !== 'string' || !/^[a-f0-9-]{36}$/i.test(result.id)) throw new Error('The release DMG was not accepted by Apple notarization.');
  run('xcrun', ['stapler', 'staple', path], { stdio: 'inherit' });
  run('xcrun', ['stapler', 'validate', path], { stdio: 'inherit' });
  return result.id;
}

export function nativeReleasePlan(version, { platform = process.platform, arch = process.arch, environment = process.env, config = {} } = {}) {
  const parsed = releaseVersion(version);
  const os = { darwin: 'macos', win32: 'windows', linux: 'linux' }[platform];
  const architecture = arch === 'x64' ? 'x86_64' : arch;
  const target = CORE_TARGETS.find((entry) => entry.os === os && entry.arch === architecture);
  if (!target) throw new Error('Release packages must be built on one of the five supported native targets.');
  if (os === 'macos') {
    if (environment.APPLE_SIGNING_IDENTITY !== APPLE_RELEASE_IDENTITY) throw new Error('Select the local Small Tale Inc. Developer ID Application identity before packaging.');
    if (!['APPLE_API_KEY', 'APPLE_API_ISSUER', 'APPLE_API_KEY_PATH'].every((name) => environment[name]?.trim())) throw new Error('Apple API notarization references are missing; use the existing local signing environment.');
  }
  if (os === 'windows' && !/^[A-Fa-f0-9]{40}$/.test(config.windowsCertificateThumbprint ?? '')) throw new Error('Windows signing is not configured. Supply the approved certificate thumbprint before preparing public installers.');
  // NSIS derives its four-part numeric file version from numeric SemVer build metadata.
  // Keep the beta prerelease for installer upgrade comparison; macOS short versions stay numeric.
  const tauriVersion = os === 'macos' ? parsed.base : os === 'windows' ? `${parsed.version}+${parsed.beta ?? 999}` : parsed.version;
  return { ...target, ...parsed, platform, nodeArch: arch, extension: os === 'windows' ? '.exe' : '', bundle: os === 'macos' ? 'dmg' : os === 'windows' ? 'nsis' : 'appimage', tauriVersion };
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
  const checks = ['architecture', 'runtime_version', 'sidecar_startup', 'clean_install', 'upgrade', 'licenses'];
  checks.push(...(plan.os === 'macos' ? ['developer_id', 'notarized', 'stapled', 'clean_account'] : plan.os === 'windows' ? ['authenticode', 'webview2'] : ['supported_baseline', 'signed_checksums']));
  return { source_sha: sha, version: plan.version, checks: Object.fromEntries(checks.map((name) => [name, 'pending'])), evidence: [] };
}
