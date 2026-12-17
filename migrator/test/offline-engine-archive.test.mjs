import { createHash } from 'node:crypto';
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import cacache from 'cacache';
import { afterAll, expect, it, vi } from 'vitest';
import { npmCache, readLockedArchive } from './offline-engine-archive.mjs';
import { SUBPROCESS_WATCHDOG_MS } from './subprocess-watchdog.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'hs2-offline-archive-'));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));
const bytes = Buffer.from('Synthetic locked archive bytes');
const release = { version: '0.5.4', integrity: `sha512-${createHash('sha512').update(bytes).digest('base64')}` };
const installed = {
  ...release,
  resolved: `https://registry.npmjs.org/@electric-sql/pglite/-/pglite-${release.version}.tgz`,
  dev: true,
};

it('HS2-SX2YWN reads verified content without a URL-index entry', async () => {
  const cache = join(scratch, 'content-only');
  const content = join(cache, '_cacache');
  await cacache.put(content, installed.resolved, bytes, { integrity: release.integrity });
  await cacache.rm.entry(content, installed.resolved);
  expect(await cacache.get.info(content, installed.resolved)).toBeNull();
  expect(await readLockedArchive(cache, installed, release)).toEqual(bytes);
});

it('HS2-SX2YWN reports a missing archive without fetching a replacement', async () => {
  await expect(readLockedArchive(join(scratch, 'missing'), installed, release)).rejects.toMatchObject({
    message: expect.stringContaining('Run npm ci in migrator'),
    cause: { code: 'ENOENT' },
  });
});

it('HS2-SX2YWN verifies disk content again and rejects corruption', async () => {
  const cache = join(scratch, 'corrupt');
  const content = join(cache, '_cacache');
  await cacache.put(content, installed.resolved, bytes, { integrity: release.integrity });
  expect(await readLockedArchive(cache, installed, release)).toEqual(bytes);
  const info = await cacache.get.info(content, installed.resolved);
  chmodSync(info.path, 0o600);
  const corrupt = Buffer.from(bytes);
  corrupt[0] ^= 1;
  writeFileSync(info.path, corrupt);
  await expect(readLockedArchive(cache, installed, release)).rejects.toMatchObject({ cause: { code: 'EINTEGRITY' } });
});

it.each([
  undefined,
  { ...installed, version: '0.0.0' },
  { ...installed, resolved: 'https://example.invalid/archive.tgz' },
  { ...installed, integrity: 'sha512-wrong' },
  { ...installed, dev: false },
])('HS2-SX2YWN refuses lock/release disagreement before accessing the cache: %j', async (entry) => {
  await expect(readLockedArchive(join(scratch, 'never-created'), entry, release)).rejects.toThrow(
    'fixture lock must match',
  );
});

it('HS2-SX2YWN resolves package-local npm cache configuration from the installing directory', () => {
  const project = join(scratch, 'package with spaces');
  const cache = join(scratch, 'package cache');
  mkdirSync(project);
  writeFileSync(join(project, 'package.json'), '{"private":true}');
  writeFileSync(join(project, '.npmrc'), `cache=${cache.replaceAll('\\', '/')}\n`);
  const emptyConfig = join(scratch, 'empty-npmrc');
  const emptyGlobalConfig = join(scratch, 'empty-global-npmrc');
  writeFileSync(emptyConfig, '');
  writeFileSync(emptyGlobalConfig, '');
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([key]) => !/^npm_config_(cache|userconfig|globalconfig|prefix|location)$/i.test(key),
    ),
  );
  env.npm_config_userconfig = emptyConfig;
  env.npm_config_globalconfig = emptyGlobalConfig;
  expect(npmCache(project, { env })).toBe(cache);
});

it.each(['entry', 'windows', 'posix'])('HS2-SX2YWN preserves the npm executable and package cwd: %s', (mode) => {
  const cwd = join(scratch, 'installing package');
  const cache = join(scratch, 'cache');
  const env = mode === 'entry' ? { npm_execpath: join(scratch, 'npm-cli.js') } : {};
  const run = vi.fn(() => `${cache}\n`);
  expect(npmCache(cwd, { env, platform: mode === 'posix' ? 'darwin' : 'win32', run })).toBe(cache);
  const [program, args, options] = run.mock.calls[0];
  expect(options).toEqual({ cwd, env, encoding: 'utf8', timeout: SUBPROCESS_WATCHDOG_MS });
  if (mode === 'entry') {
    expect(program).toBe(process.execPath);
    expect(args[0]).toBe(env.npm_execpath);
  } else if (mode === 'windows') {
    expect(program).toBe('cmd.exe');
    expect(args).toEqual(['/d', '/s', '/c', 'npm.cmd config get cache --logs-max=0 --no-update-notifier']);
  } else {
    expect(program).toBe('npm');
    expect(args.slice(0, 3)).toEqual(['config', 'get', 'cache']);
  }
});

it.each(['', 'relative-cache', 'null'])('HS2-SX2YWN refuses invalid cache configuration: %s', (output) => {
  expect(() => npmCache(scratch, { run: () => output })).toThrow();
});
