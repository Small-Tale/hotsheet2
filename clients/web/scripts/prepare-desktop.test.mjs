import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { expect, it } from 'vitest';

import { TAURI_TARGETS } from '../../../scripts/platform-matrix.mjs';
import {
  aiDrivePackage,
  claimBackendPackage,
  copyPackageFiles,
  notifierPackage,
  ticketSourcePackage,
  verifyPackageSources,
} from '../../../scripts/ticket-source-package.mjs';
import { desktopResourcePlan, desktopTarget } from './desktop-node-runtime.mjs';

const ticketSourceManifests = new URL('../../../crates/hotsheet-extsync/bundled/', import.meta.url);

it.each([
  ['darwin', 'arm64', ''],
  ['linux', 'x64', ''],
  ['win32', 'arm64', '.exe'],
  ['win32', 'x64', '.exe'],
])('HS2-5P32MR stages the first-party plugin directories for %s/%s', (platform, arch, extension) => {
  const root = mkdtempSync(resolve(tmpdir(), 'hotsheet-desktop-resources-'));
  try {
    const release = resolve(root, 'target/release');
    const resources = resolve(root, 'resources');
    const bundled = resolve(root, 'crates/hotsheet-extsync/bundled');
    const providers = ['github', 'gitlab', 'jira'];
    mkdirSync(release, { recursive: true });
    cpSync(ticketSourceManifests, bundled, { recursive: true });
    for (const provider of providers.slice(0, 2)) {
      writeFileSync(resolve(release, `hs-ticket-source-${provider}${extension}`), provider);
    }
    const files = ticketSourcePackage(
      root,
      release,
      resolve(resources, 'ticket-sources'),
      desktopTarget(platform, arch).extension,
    );
    expect(() => verifyPackageSources(files)).toThrow(/hs-ticket-source-jira/);
    expect(existsSync(resources)).toBe(false);
    writeFileSync(resolve(release, `hs-ticket-source-jira${extension}`), 'jira');

    verifyPackageSources(files);
    copyPackageFiles(files);

    for (const provider of providers) {
      const program = `hs-ticket-source-${provider}${extension}`;
      const dir = resolve(resources, 'ticket-sources', provider);
      const manifest = readFileSync(resolve(dir, 'manifest.toml'), 'utf8');
      const binary = resolve(dir, 'bin', program);
      expect(manifest).toBe(readFileSync(new URL(`${provider}/manifest.toml`, ticketSourceManifests), 'utf8'));
      expect(manifest).toContain(`id = "${provider}"`);
      expect(manifest).toContain(`"bin/${program}"`);
      expect(readFileSync(binary, 'utf8')).toBe(provider);
      if (process.platform !== 'win32') expect(statSync(binary).mode & 0o111).toBe(0o111);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

const aiDriveManifest = new URL('../../../crates/hotsheet-ai-drive/bundled/ai-drive/manifest.toml', import.meta.url);

it.each([
  ['darwin', 'arm64', ''],
  ['linux', 'x64', ''],
  ['win32', 'arm64', '.exe'],
  ['win32', 'x64', '.exe'],
])('HS2-FDNC72 stages the packaged ai_drive plugin for %s/%s', (platform, arch, extension) => {
  const root = mkdtempSync(resolve(tmpdir(), 'hotsheet-desktop-resources-'));
  try {
    const release = resolve(root, 'target/release');
    const resources = resolve(root, 'resources');
    mkdirSync(release, { recursive: true });
    mkdirSync(resolve(root, 'crates/hotsheet-ai-drive/bundled/ai-drive'), { recursive: true });
    cpSync(aiDriveManifest, resolve(root, 'crates/hotsheet-ai-drive/bundled/ai-drive/manifest.toml'));
    const files = aiDrivePackage(
      root,
      release,
      resolve(resources, 'ai-drives'),
      desktopTarget(platform, arch).extension,
    );
    expect(() => verifyPackageSources(files)).toThrow(/hs-ai-drive/);
    writeFileSync(resolve(release, `hs-ai-drive${extension}`), 'ai-drive');

    verifyPackageSources(files);
    copyPackageFiles(files);

    const dir = resolve(resources, 'ai-drives/ai-drive');
    const manifest = readFileSync(resolve(dir, 'manifest.toml'), 'utf8');
    const binary = resolve(dir, 'bin', `hs-ai-drive${extension}`);
    expect(manifest).toBe(readFileSync(aiDriveManifest, 'utf8'));
    expect(manifest).toContain('id = "ai-drive"');
    expect(manifest).toContain('capabilities = ["ai_drive"]');
    // Each platform's manifest names the executable this target stages.
    expect(manifest).toContain(extension ? `"bin/hs-ai-drive${extension}"` : 'program = "bin/hs-ai-drive"');
    expect(readFileSync(binary, 'utf8')).toBe('ai-drive');
    if (process.platform !== 'win32') expect(statSync(binary).mode & 0o111).toBe(0o111);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

it('HS2-FDNC72 desktop prepare builds and stages the ai_drive executable', () => {
  const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
  expect(pkg.scripts['desktop:prepare']).toMatch(/-p hotsheet-ai-drive .*--bins/);
  const prepare = readFileSync(new URL('./prepare-desktop.mjs', import.meta.url), 'utf8');
  expect(prepare).toContain("aiDrivePackage(root, resolve(root, 'target/release'), resolve(resources, 'ai-drives')");
});

const notifierManifest = new URL('../../../crates/hotsheet-notifiers/bundled/notifiers/manifest.toml', import.meta.url);

it.each([
  ['darwin', 'arm64', ''],
  ['linux', 'x64', ''],
  ['win32', 'arm64', '.exe'],
  ['win32', 'x64', '.exe'],
])('HS2-4JVJEV stages the packaged notifier plugin for %s/%s', (platform, arch, extension) => {
  const root = mkdtempSync(resolve(tmpdir(), 'hotsheet-desktop-resources-'));
  try {
    const release = resolve(root, 'target/release');
    const resources = resolve(root, 'resources');
    mkdirSync(release, { recursive: true });
    mkdirSync(resolve(root, 'crates/hotsheet-notifiers/bundled/notifiers'), { recursive: true });
    cpSync(notifierManifest, resolve(root, 'crates/hotsheet-notifiers/bundled/notifiers/manifest.toml'));
    const files = notifierPackage(
      root,
      release,
      resolve(resources, 'notifiers'),
      desktopTarget(platform, arch).extension,
    );
    expect(() => verifyPackageSources(files)).toThrow(/hs-notifier/);
    writeFileSync(resolve(release, `hs-notifier${extension}`), 'notifier');

    verifyPackageSources(files);
    copyPackageFiles(files);

    const dir = resolve(resources, 'notifiers/notifiers');
    const manifest = readFileSync(resolve(dir, 'manifest.toml'), 'utf8');
    const binary = resolve(dir, 'bin', `hs-notifier${extension}`);
    expect(manifest).toBe(readFileSync(notifierManifest, 'utf8'));
    expect(manifest).toContain('id = "notifiers"');
    expect(manifest).toContain('capabilities = ["notifier"]');
    // Each platform's manifest names the executable this target stages.
    expect(manifest).toContain(extension ? `"bin/hs-notifier${extension}"` : 'program = "bin/hs-notifier"');
    expect(readFileSync(binary, 'utf8')).toBe('notifier');
    if (process.platform !== 'win32') expect(statSync(binary).mode & 0o111).toBe(0o111);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

it('HS2-4JVJEV desktop prepare builds and stages the notifier executable', () => {
  const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
  expect(pkg.scripts['desktop:prepare']).toMatch(/-p hotsheet-notifiers .*--bins/);
  const prepare = readFileSync(new URL('./prepare-desktop.mjs', import.meta.url), 'utf8');
  expect(prepare).toContain("notifierPackage(root, resolve(root, 'target/release'), resolve(resources, 'notifiers')");
});

const claimBackendManifest = new URL(
  '../../../crates/hotsheet-resource-claims/bundled/claim-backends/manifest.toml',
  import.meta.url,
);

it.each([
  ['darwin', 'arm64', ''],
  ['linux', 'x64', ''],
  ['win32', 'arm64', '.exe'],
  ['win32', 'x64', '.exe'],
])('HS2-EPAEFN stages the packaged claim-backends bridge for %s/%s', (platform, arch, extension) => {
  const root = mkdtempSync(resolve(tmpdir(), 'hotsheet-desktop-resources-'));
  try {
    const release = resolve(root, 'target/release');
    const resources = resolve(root, 'resources');
    mkdirSync(release, { recursive: true });
    mkdirSync(resolve(root, 'crates/hotsheet-resource-claims/bundled/claim-backends'), { recursive: true });
    cpSync(claimBackendManifest, resolve(root, 'crates/hotsheet-resource-claims/bundled/claim-backends/manifest.toml'));
    const files = claimBackendPackage(
      root,
      release,
      resolve(resources, 'claim-backends'),
      desktopTarget(platform, arch).extension,
    );
    expect(() => verifyPackageSources(files)).toThrow(/hs-claim-backend/);
    writeFileSync(resolve(release, `hs-claim-backend${extension}`), 'bridge');

    verifyPackageSources(files);
    copyPackageFiles(files);

    const dir = resolve(resources, 'claim-backends/claim-backends');
    const manifest = readFileSync(resolve(dir, 'manifest.toml'), 'utf8');
    const binary = resolve(dir, 'bin', `hs-claim-backend${extension}`);
    expect(manifest).toBe(readFileSync(claimBackendManifest, 'utf8'));
    expect(manifest).toContain('id = "claim-backends"');
    expect(manifest).toContain('capabilities = ["claim_backend"]');
    // Each platform's manifest names the executable this target stages.
    expect(manifest).toContain(extension ? `"bin/hs-claim-backend${extension}"` : 'program = "bin/hs-claim-backend"');
    expect(readFileSync(binary, 'utf8')).toBe('bridge');
    if (process.platform !== 'win32') expect(statSync(binary).mode & 0o111).toBe(0o111);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

it('HS2-EPAEFN desktop prepare builds and stages the claim-backends bridge', () => {
  const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
  expect(pkg.scripts['desktop:prepare']).toMatch(/-p hotsheet-resource-claims --bins/);
  const prepare = readFileSync(new URL('./prepare-desktop.mjs', import.meta.url), 'utf8');
  expect(prepare).toContain('claimBackendPackage(');
  expect(prepare).toContain("resolve(resources, 'claim-backends')");
});

it.each([
  ['darwin', 'arm64', 'aarch64-apple-darwin', ''],
  ['darwin', 'x64', 'x86_64-apple-darwin', ''],
  ['linux', 'arm64', 'aarch64-unknown-linux-gnu', ''],
  ['linux', 'x64', 'x86_64-unknown-linux-gnu', ''],
  ['win32', 'arm64', 'aarch64-pc-windows-msvc', '.exe'],
  ['win32', 'x64', 'x86_64-pc-windows-msvc', '.exe'],
])('HS2-KY5X6J HS2-D80Q2V stages %s/%s with Tauri sidecar names', (platform, arch, triple, extension) => {
  expect(desktopTarget(platform, arch)).toEqual({ triple, extension });
  const plan = desktopResourcePlan('/synthetic/root', '/synthetic/binaries', '/synthetic/node', platform, arch);
  expect(plan).toHaveLength(5);
  expect(plan[0]).toEqual({
    source: '/synthetic/node',
    destination: resolve('/synthetic/binaries', `node-${triple}${extension}`),
  });
  for (const [index, name] of ['hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate', 'hotsheet-mcp'].entries())
    expect(plan[index + 1]).toEqual({
      source: resolve('/synthetic/root', 'target/release', `${name}${extension}`),
      destination: resolve('/synthetic/binaries', `${name}-${triple}${extension}`),
    });
});

it('HS2-KY5X6J HS2-D80Q2V rejects unsupported desktop resource targets explicitly', () => {
  expect(() => desktopTarget('linux', 'ia32')).toThrow(/Unsupported Hot Sheet desktop resource target/);
  expect(() => desktopTarget('win32', 'ia32')).toThrow(/Unsupported Hot Sheet desktop resource target/);
});

it('HS2-KY5X6J verifies staged Windows sidecars before the unsigned shell build', () => {
  const workflow = readFileSync(new URL('../../../.github/workflows/platforms.yml', import.meta.url), 'utf8');
  const prepare = workflow.indexOf('- name: Prepare the desktop resources');
  const verify = workflow.indexOf('- name: Verify Windows desktop sidecars');
  const build = workflow.indexOf('- name: Unsigned desktop build');
  expect(prepare).toBeGreaterThan(0);
  expect(verify).toBeGreaterThan(prepare);
  expect(build).toBeGreaterThan(verify);
  expect(workflow).toContain("matrix.os == 'windows' && steps.prepare.outcome == 'success'");
  expect(workflow).toContain('"$name-$triple.exe"');
  expect(workflow).toContain('"node-$triple.exe"');
  expect(workflow).toContain('matrix.bundle_args');
  expect(TAURI_TARGETS.filter((target) => target.os === 'windows').map((target) => target.bundle_args)).toEqual([
    '--no-bundle',
    '--no-bundle',
  ]);
});
