import { lstatSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * HS2-14BRKF: a mocked Playwright spec once reached the real dev bridge, which opened `clients/web`
 * as a project and ran Hot Sheet setup there. The bridge now refuses that, and this guard catches any
 * other route to the same leak: Playwright's global setup fingerprints every path Hot Sheet project
 * setup writes, in the web package and the repository root, and global teardown fails the run when
 * any of them appeared, changed or disappeared. Paths a live Hot Sheet or AI session rewrites in a
 * developer checkout (the root `.hotsheet2/` and `.claude/`) are left out of the root set.
 */
export const PACKAGE_SETUP_OUTPUTS = [
  'AGENTS.md',
  'CLAUDE.md',
  '.mcp.json',
  '.codex',
  '.hotsheet2',
  '.agents/mcp_config.json',
  '.agents/skills',
  '.claude/settings.json',
  '.claude/settings.local.json',
  '.claude/skills',
];
export const REPOSITORY_SETUP_OUTPUTS = ['AGENTS.md', 'CLAUDE.md', '.mcp.json', '.codex', '.agents/mcp_config.json'];

const packageDirectory = fileURLToPath(new URL('..', import.meta.url));

/** The directories and setup output paths the guard watches for this package. */
export function watchedSetupOutputs(packageRoot = packageDirectory) {
  return [
    { root: resolve(packageRoot), paths: PACKAGE_SETUP_OUTPUTS },
    { root: resolve(packageRoot, '../..'), paths: REPOSITORY_SETUP_OUTPUTS },
  ];
}

/**
 * A map from every file or link under the watched paths to its size and modification time. A missing
 * path contributes nothing, so a created path shows up as new keys.
 */
export function fingerprintSetupOutputs(watched, fs = { lstatSync, readdirSync }) {
  const prints = new Map();
  const visit = (path) => {
    let stat;
    try {
      stat = fs.lstatSync(path);
    } catch (error) {
      if (error?.code === 'ENOENT' || error?.code === 'ENOTDIR') return;
      throw error;
    }
    if (stat.isDirectory()) {
      prints.set(`${path}/`, 'directory');
      for (const entry of fs.readdirSync(path)) visit(join(path, entry));
    } else prints.set(path, `${stat.size}:${stat.mtimeMs}`);
  };
  for (const { root, paths } of watched) for (const path of paths) visit(join(root, path));
  return prints;
}

/** Paths whose fingerprint differs between the two snapshots, sorted. */
export function changedSetupOutputs(before, after) {
  const changed = new Set();
  for (const [path, print] of after) if (before.get(path) !== print) changed.add(path);
  for (const path of before.keys()) if (!after.has(path)) changed.add(path);
  return [...changed].sort();
}

export function setupOutputLeakMessage(changed) {
  return [
    `A Playwright run created or changed Hot Sheet setup output in the repository (HS2-14BRKF):`,
    ...changed.map((path) => `  ${path}`),
    'A spec reached the real dev bridge or CLI with a project root inside the checkout. Mock',
    '/__hotsheet/projects/open or open a temporary fixture project, then delete these files.',
  ].join('\n');
}

/** Playwright `globalSetup`: snapshot now, and return the teardown that fails on any leak. */
export default function setupOutputLeakGuard() {
  const watched = watchedSetupOutputs();
  const before = fingerprintSetupOutputs(watched);
  return () => {
    const changed = changedSetupOutputs(before, fingerprintSetupOutputs(watched));
    if (changed.length > 0) throw new Error(setupOutputLeakMessage(changed));
  };
}
