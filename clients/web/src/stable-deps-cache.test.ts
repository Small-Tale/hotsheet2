import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readdir, readFile, rm, stat, symlink, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { createLogger, createServer, type Logger } from 'vite';
import { afterEach, describe, expect, it } from 'vitest';

import {
  KEPT_ENTRIES,
  pruneStore,
  publishToStore,
  seedFromStore,
  stableDepsCachePlugin,
  viteHash,
} from './stable-deps-cache';

const scratch: string[] = [];
afterEach(async () => {
  await Promise.all(scratch.splice(0).map((path) => rm(path, { recursive: true, force: true, maxRetries: 5 })));
});

async function temporaryDirectory(prefix: string): Promise<string> {
  const path = await mkdtemp(join(tmpdir(), prefix));
  scratch.push(path);
  return path;
}

/**
 * A stable-dev-shaped layout: one installed dependency tree, and sibling snapshots that each link
 * it as `node_modules` and own a private `.vite-cache`, as `stable-dev.mjs` lays them out.
 */
async function layout() {
  const base = await temporaryDirectory('hotsheet-stable-deps-');
  const source = join(base, 'source');
  const dependency = join(source, 'node_modules', 'fake-dependency');
  await mkdir(dependency, { recursive: true });
  await writeFile(join(source, 'node_modules', '.package-lock.json'), '{"lockfileVersion":3,"revision":1}');
  await writeFile(
    join(dependency, 'package.json'),
    JSON.stringify({ name: 'fake-dependency', version: '1.0.0', type: 'module', main: 'index.js' }),
  );
  await writeFile(join(dependency, 'index.js'), 'export const marker = "first build";\n');
  const parent = join(base, 'snapshots');
  const store = join(parent, 'vite-deps');
  let count = 0;
  const snapshot = async () => {
    const root = join(parent, `hotsheet-web-stable-${count++}`);
    await mkdir(root, { recursive: true });
    await writeFile(join(root, 'index.html'), '<script type="module">import "fake-dependency";</script>');
    await symlink(
      join(source, 'node_modules'),
      join(root, 'node_modules'),
      process.platform === 'win32' ? 'junction' : 'dir',
    );
    return root;
  };
  return { source, dependency, store, snapshot };
}

/** Start a real Vite server the way the stable-dev config does, and wait for the plugin's outcome. */
async function startStable(root: string, store: string) {
  const messages: string[] = [];
  let settle!: (message: string) => void;
  const outcome = new Promise<string>((resolveOutcome) => (settle = resolveOutcome));
  const base = createLogger('silent');
  const record = (message: string) => {
    messages.push(message);
    if (/HS2-H3X4JB/.test(message)) settle(message);
  };
  const logger: Logger = { ...base, info: record, warn: record, warnOnce: record };
  const server = await createServer({
    configFile: false,
    root,
    cacheDir: join(root, '.vite-cache'),
    logLevel: 'info',
    customLogger: logger,
    optimizeDeps: { noDiscovery: true, include: ['fake-dependency'] },
    server: { host: '127.0.0.1', port: 0, hmr: false, watch: null },
    plugins: [stableDepsCachePlugin({ HOTSHEET_WEB_STABLE_DEV: '1', HOTSHEET_VITE_SHARED_DEPS_DIR: store })],
  });
  try {
    await server.listen();
    const message = await outcome;
    const bundle = await readFile(join(root, '.vite-cache', 'deps', 'fake-dependency.js'), 'utf8');
    return { message, messages, bundle };
  } finally {
    await server.close();
  }
}

describe('HS2-H3X4JB shared stable-dev dependency pre-bundles', () => {
  it('publishes a verified pre-bundle once and seeds the next snapshot without re-optimizing', async () => {
    const { dependency, store, snapshot } = await layout();
    const cold = await startStable(await snapshot(), store);
    // Published only because Vite's own config hash equals the plugin's replica.
    expect(cold.message).toMatch(/: published in \d+ ms/);
    expect(cold.bundle).toContain('first build');

    // The installed source changes but the lockfile does not; Vite's own cache would keep the old
    // bundle too. Serving it proves the second snapshot used the store instead of pre-bundling.
    await writeFile(join(dependency, 'index.js'), 'export const marker = "second build";\n');
    const warm = await startStable(await snapshot(), store);
    expect(warm.message).toMatch(/reused from [0-9a-f]{16} in \d+ ms/);
    expect(warm.bundle).toContain('first build');
    expect(warm.messages.join('\n')).not.toMatch(/Re-optimizing|Forced re-optimization/);
    expect(await readdir(store)).toHaveLength(1);
  });

  it('pre-bundles again, under a new entry, when the lockfile changes', async () => {
    const { source, dependency, store, snapshot } = await layout();
    await startStable(await snapshot(), store);
    await writeFile(join(dependency, 'index.js'), 'export const marker = "upgraded";\n');
    await writeFile(join(source, 'node_modules', '.package-lock.json'), '{"lockfileVersion":3,"revision":2}');
    const upgraded = await startStable(await snapshot(), store);
    expect(upgraded.message).toMatch(/: published in \d+ ms/);
    expect(upgraded.bundle).toContain('upgraded');
    expect(await readdir(store)).toHaveLength(2);
  });

  it('stays inert outside the stable-dev launcher', async () => {
    for (const environment of [
      { HOTSHEET_WEB_STABLE_DEV: '1' },
      { HOTSHEET_WEB_STABLE_DEV: '1', HOTSHEET_VITE_SHARED_DEPS_DIR: ' ' },
      { HOTSHEET_VITE_SHARED_DEPS_DIR: '/store' },
    ]) {
      const plugin = stableDepsCachePlugin(environment);
      const configureServer = plugin.configureServer as (server: never) => Promise<void>;
      // Returns before reading the server, so an empty object is never dereferenced.
      await expect(configureServer({} as never)).resolves.toBeUndefined();
    }
  });
});

describe('HS2-H3X4JB pre-bundle store operations', () => {
  async function committedCache(directory: string, configHash: string) {
    await mkdir(directory, { recursive: true });
    await writeFile(
      join(directory, '_metadata.json'),
      JSON.stringify({ hash: 'h', lockfileHash: 'lock1234', configHash, browserHash: 'b', optimized: {}, chunks: {} }),
    );
    await mkdir(join(directory, 'nested'));
    await writeFile(join(directory, 'nested', 'chunk.js'), 'export {};');
  }

  it('refuses to publish a cache whose config hash the replica did not produce', async () => {
    const base = await temporaryDirectory('hotsheet-stable-store-');
    await committedCache(join(base, 'deps'), 'aaaaaaaa');
    expect(await publishToStore(join(base, 'store'), 'key', join(base, 'deps'), 'bbbbbbbb')).toBe('unverified');
    expect(existsSync(join(base, 'store', 'key'))).toBe(false);
  });

  it('lets exactly one of two concurrent publishers place an entry', async () => {
    const base = await temporaryDirectory('hotsheet-stable-store-');
    await committedCache(join(base, 'a'), 'cccccccc');
    await committedCache(join(base, 'b'), 'cccccccc');
    const store = join(base, 'store');
    const results = await Promise.all([
      publishToStore(store, 'key', join(base, 'a'), 'cccccccc'),
      publishToStore(store, 'key', join(base, 'b'), 'cccccccc'),
    ]);
    expect(results.sort()).toEqual(['exists', 'published']);
    // The loser left no temporary copy behind.
    expect(await readdir(store)).toEqual(['key']);
    expect(await readFile(join(store, 'key', 'nested', 'chunk.js'), 'utf8')).toBe('export {};');
  });

  it('seeds a private copy stamped with this snapshot config hash, and never over an existing cache', async () => {
    const base = await temporaryDirectory('hotsheet-stable-store-');
    await committedCache(join(base, 'store', 'key'), 'oldroot1');
    const deps = join(base, 'snapshot', '.vite-cache', 'deps');
    expect(await seedFromStore(join(base, 'store'), 'missing', deps, 'newroot1')).toBe(false);
    expect(await seedFromStore(join(base, 'store'), 'key', deps, 'newroot1')).toBe(true);
    const metadata = JSON.parse(await readFile(join(deps, '_metadata.json'), 'utf8')) as Record<string, string>;
    expect(metadata.configHash).toBe('newroot1');
    expect(metadata.hash).toBe(viteHash('lock1234newroot1'));
    expect(metadata.lockfileHash).toBe('lock1234');
    // Bundles are links to the immutable entry; the stamped metadata is a private copy.
    expect((await stat(join(deps, 'nested', 'chunk.js'))).nlink).toBe(2);
    expect((await stat(join(deps, '_metadata.json'))).nlink).toBe(1);
    // The store entry itself is never rewritten.
    expect(await readFile(join(base, 'store', 'key', '_metadata.json'), 'utf8')).toContain('oldroot1');
    expect(await seedFromStore(join(base, 'store'), 'key', deps, 'another1')).toBe(false);
    expect(await readdir(join(base, 'snapshot', '.vite-cache'))).toEqual(['deps']);
  });

  it('keeps the newest entries and removes only abandoned temporary copies', async () => {
    const store = await temporaryDirectory('hotsheet-stable-store-');
    const now = Date.now();
    const names = Array.from({ length: KEPT_ENTRIES + 2 }, (_, index) => `entry-${index}`);
    for (const [index, name] of names.entries()) {
      await mkdir(join(store, name));
      const seconds = (now - (index + 1) * 60_000) / 1000;
      await utimes(join(store, name), seconds, seconds);
    }
    await mkdir(join(store, 'entry-x.tmp-1-live'));
    await mkdir(join(store, 'entry-y.tmp-2-dead'));
    const old = (now - 2 * 60 * 60 * 1000) / 1000;
    await utimes(join(store, 'entry-y.tmp-2-dead'), old, old);
    const removed = (await pruneStore(store, now)).map((path) => resolve(path));
    expect(removed.sort()).toEqual(
      [...names.slice(KEPT_ENTRIES), 'entry-y.tmp-2-dead'].map((name) => resolve(store, name)).sort(),
    );
    expect((await readdir(store)).sort()).toEqual([...names.slice(0, KEPT_ENTRIES), 'entry-x.tmp-1-live'].sort());
  });
});
