import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterEach, describe, expect, it } from 'vitest';

import {
  changedSetupOutputs,
  fingerprintSetupOutputs,
  PACKAGE_SETUP_OUTPUTS,
  REPOSITORY_SETUP_OUTPUTS,
  setupOutputLeakMessage,
  watchedSetupOutputs,
} from './setup-output-leak-guard.mjs';

const roots = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});
/** A synthetic checkout: `<repo>/clients/web` with the tracked Kerf skills the package really has. */
function checkout() {
  const repo = mkdtempSync(join(tmpdir(), 'hs2-14brkf-')),
    pkg = join(repo, 'clients', 'web');
  roots.push(repo);
  mkdirSync(join(pkg, '.claude', 'skills', 'kerf-ui'), { recursive: true });
  writeFileSync(join(pkg, '.claude', 'skills', 'kerf-ui', 'SKILL.md'), 'kerf');
  writeFileSync(join(repo, 'AGENTS.md'), 'root guidance');
  return { repo, pkg, watched: watchedSetupOutputs(pkg) };
}

describe('HS2-14BRKF: Playwright fails when a run writes Hot Sheet setup output into the repository', () => {
  it('watches the package and the repository root', () => {
    const pkg = fileURLToPath(new URL('..', import.meta.url));
    expect(watchedSetupOutputs()).toEqual([
      { root: resolve(pkg), paths: PACKAGE_SETUP_OUTPUTS },
      { root: resolve(pkg, '../..'), paths: REPOSITORY_SETUP_OUTPUTS },
    ]);
  });

  it('covers every path the leaked setup wrote into clients/web', () => {
    for (const path of [
      'AGENTS.md',
      'CLAUDE.md',
      '.mcp.json',
      '.codex',
      '.hotsheet2',
      '.agents/mcp_config.json',
      '.agents/skills',
      '.claude/settings.local.json',
      '.claude/skills',
    ])
      expect(PACKAGE_SETUP_OUTPUTS).toContain(path);
  });

  it('passes an untouched checkout, including its tracked skills and root guidance', () => {
    const { watched } = checkout();
    expect(changedSetupOutputs(fingerprintSetupOutputs(watched), fingerprintSetupOutputs(watched))).toEqual([]);
  });

  it('reports setup files created in the package, sorted', () => {
    const { pkg, watched } = checkout();
    const before = fingerprintSetupOutputs(watched);
    writeFileSync(join(pkg, 'AGENTS.md'), 'leak');
    mkdirSync(join(pkg, '.codex'));
    writeFileSync(join(pkg, '.codex', 'config.toml'), 'leak');
    mkdirSync(join(pkg, '.claude', 'skills', 'hotsheet'));
    writeFileSync(join(pkg, '.claude', 'skills', 'hotsheet', 'SKILL.md'), 'leak');
    writeFileSync(join(pkg, '.claude', 'settings.local.json'), '{}');
    expect(changedSetupOutputs(before, fingerprintSetupOutputs(watched))).toEqual(
      [
        join(pkg, '.claude', 'settings.local.json'),
        `${join(pkg, '.claude', 'skills', 'hotsheet')}/`,
        join(pkg, '.claude', 'skills', 'hotsheet', 'SKILL.md'),
        `${join(pkg, '.codex')}/`,
        join(pkg, '.codex', 'config.toml'),
        join(pkg, 'AGENTS.md'),
      ].sort(),
    );
  });

  it('reports a rewritten or removed repository-root file', () => {
    const { repo, watched } = checkout();
    const before = fingerprintSetupOutputs(watched);
    writeFileSync(join(repo, 'AGENTS.md'), 'rewritten root guidance');
    expect(changedSetupOutputs(before, fingerprintSetupOutputs(watched))).toEqual([join(repo, 'AGENTS.md')]);
    rmSync(join(repo, 'AGENTS.md'));
    expect(changedSetupOutputs(before, fingerprintSetupOutputs(watched))).toEqual([join(repo, 'AGENTS.md')]);
  });

  it('ignores the root .hotsheet2 and .claude a live session rewrites', () => {
    const { repo, watched } = checkout();
    const before = fingerprintSetupOutputs(watched);
    mkdirSync(join(repo, '.hotsheet2'));
    writeFileSync(join(repo, '.hotsheet2', 'worklist.md'), 'queue');
    mkdirSync(join(repo, '.claude'));
    writeFileSync(join(repo, '.claude', 'settings.local.json'), '{}');
    expect(changedSetupOutputs(before, fingerprintSetupOutputs(watched))).toEqual([]);
  });

  it('names the ticket and every path in the failure', () => {
    const message = setupOutputLeakMessage(['/Users/synthetic/hs2/clients/web/AGENTS.md']);
    expect(message).toContain('HS2-14BRKF');
    expect(message).toContain('/Users/synthetic/hs2/clients/web/AGENTS.md');
  });

  it('rethrows a read error other than a missing path', () => {
    const fs = {
      lstatSync: () => {
        throw Object.assign(new Error('denied'), { code: 'EACCES' });
      },
      readdirSync: () => [],
    };
    expect(() => fingerprintSetupOutputs([{ root: '/x', paths: ['AGENTS.md'] }], fs)).toThrow('denied');
  });
});
