import { createHash, randomBytes } from 'node:crypto';
import { constants, existsSync, readFileSync, realpathSync, statSync } from 'node:fs';
import { copyFile, link, mkdir, readdir, readFile, rename, rm, stat, writeFile } from 'node:fs/promises';
import { dirname, join, relative, resolve } from 'node:path';

import { type Plugin, version as viteVersion } from 'vite';

import { nonBlank } from './machine-home';

/**
 * HS2-H3X4JB: a shared store of verified dependency pre-bundles for the frozen stable-dev snapshot.
 *
 * Each stable-dev process serves a private copy of the Vite dependency cache inside its own snapshot
 * (HS2-N9RD7X, HS2-ATE664). Vite cannot reuse one snapshot's cache in the next: its config hash
 * includes `config.root`, the per-snapshot path, so every start pre-bundled cold. That took 0.2 s on
 * macOS but about 80 s on a Windows x64 runner. This store keeps each verified pre-bundle once,
 * outside every snapshot. A start copies a matching entry into its own cache before Vite loads it,
 * and stamps it with this snapshot's config hash.
 *
 * Vite still checks the lockfile hash and the config hash itself, so a stale entry is pre-bundled
 * again rather than served. An entry is published only when Vite's own config hash equals this
 * module's replica of it, which proves the replica matches the installed Vite.
 */

const METADATA = '_metadata.json';
const COPY_CONCURRENCY = 16;
/** Complete entries kept after a publish; older ones are removed (each is about 13 MB). */
export const KEPT_ENTRIES = 3;
/** A temporary copy older than this belongs to a process that died while copying. */
const ABANDONED_COPY_MS = 60 * 60 * 1000;
const TEMPORARY_MARK = '.tmp-';
const ROOT_PLACEHOLDER = '<stable-dev-snapshot-root>';

/** Vite's `getHash`: the first eight hexadecimal digits of a SHA-256 digest. */
export function viteHash(text: string): string {
  return createHash('sha256').update(text).digest('hex').slice(0, 8);
}

interface DepOptimizationMetadataFile {
  hash: string;
  lockfileHash: string;
  configHash: string;
  browserHash: string;
  [key: string]: unknown;
}

/** The slice of a Vite environment's config (`server.environments.client.config`) its dependency hash reads. */
export interface HashedEnvironmentConfig {
  root: string;
  cacheDir: string;
  mode: string;
  keepProcessEnv?: boolean;
  resolve: unknown;
  assetsInclude: unknown;
  plugins: readonly { name: string }[];
  optimizeDeps: {
    include?: string[];
    exclude?: string[];
    esbuildOptions?: { plugins?: { name: string }[] } & Record<string, unknown>;
  };
}

/**
 * The text Vite's `getConfigHash` hashes, read from the environment's own config proxy, as Vite reads
 * it once the server's environments exist.
 */
export function viteConfigHashInput(config: HashedEnvironmentConfig): string {
  const { optimizeDeps } = config;
  const unique = (values: string[]) => [...new Set(values)].sort();
  return JSON.stringify(
    {
      define: !config.keepProcessEnv ? process.env.NODE_ENV || config.mode : null,
      root: config.root,
      resolve: config.resolve,
      assetsInclude: config.assetsInclude,
      plugins: config.plugins.map((plugin) => plugin.name),
      optimizeDeps: {
        include: optimizeDeps.include ? unique(optimizeDeps.include) : undefined,
        exclude: optimizeDeps.exclude ? unique(optimizeDeps.exclude) : undefined,
        esbuildOptions: {
          ...optimizeDeps.esbuildOptions,
          plugins: optimizeDeps.esbuildOptions?.plugins?.map((plugin) => plugin.name),
        },
      },
    },
    (_key, value: unknown) => (typeof value === 'function' || value instanceof RegExp ? String(value) : value),
  );
}

/**
 * The npm lockfile Vite reads for its lockfile hash, looked up from `root` upwards, plus the
 * `patches` directory's modification time beside it, as Vite's own lockfile hash adds.
 */
function lockfileDigest(root: string): string {
  for (let directory = root; ; directory = dirname(directory)) {
    const path = join(directory, 'node_modules', '.package-lock.json');
    if (existsSync(path)) {
      const patches = join(directory, 'patches');
      const patched = existsSync(patches) && statSync(patches).isDirectory() ? String(statSync(patches).mtimeMs) : '';
      return createHash('sha256').update(readFileSync(path)).update(patched).digest('hex');
    }
    if (dirname(directory) === directory) return '';
  }
}

function realNodeModules(root: string): string {
  try {
    return realpathSync.native(join(root, 'node_modules'));
  } catch {
    return '';
  }
}

/**
 * The store entry for a resolved config. It covers everything Vite's dependency hash covers except
 * the snapshot root, plus the Vite version and the path from the dependency cache to the real
 * `node_modules`: the metadata's `src` and `file` paths and the sourcemaps are relative to that
 * directory, so an entry fits only snapshots at the same depth beside the same dependencies.
 */
export function stableDepsCacheKey(
  config: HashedEnvironmentConfig,
  configHashInput = viteConfigHashInput(config),
  { lockfile = lockfileDigest(config.root), nodeModules = realNodeModules(config.root) } = {},
): string {
  let canonical = configHashInput;
  for (const form of new Set([config.root, config.root.replaceAll('/', '\\')]))
    canonical = canonical.replaceAll(JSON.stringify(form).slice(1, -1), ROOT_PLACEHOLDER);
  return createHash('sha256')
    .update(
      JSON.stringify({
        vite: viteVersion,
        lockfile,
        config: canonical,
        dependencies: relative(join(config.cacheDir, 'deps'), nodeModules),
      }),
    )
    .digest('hex')
    .slice(0, 16);
}

/**
 * Copy a directory tree, a bounded number of files at a time. With `linkExcept`, every other file
 * is hard-linked instead, falling back to a copy (a copy-on-write clone where the volume supports
 * one) when linking fails, as across volumes. A seeded snapshot links the immutable store entry's
 * bundles, which Vite only reads, so a start writes no new bundle bytes. That matters most on
 * Windows, where every new file costs tens of milliseconds (HS2-RSZ3TW); the one file it rewrites,
 * the metadata, is always a private copy.
 */
export async function copyTree(source: string, target: string, linkExcept?: string): Promise<number> {
  const files: string[] = [];
  const directories = [''];
  for (const directory of directories) {
    await mkdir(join(target, directory), { recursive: true });
    for (const entry of await readdir(join(source, directory), { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) directories.push(path);
      else if (entry.isFile()) files.push(path);
    }
  }
  let next = 0;
  const worker = async () => {
    for (let path = files[next++]; path !== undefined; path = files[next++]) {
      const [from, to] = [join(source, path), join(target, path)];
      if (linkExcept === undefined || path === linkExcept) await copyFile(from, to, constants.COPYFILE_FICLONE);
      else await link(from, to).catch(() => copyFile(from, to, constants.COPYFILE_FICLONE));
    }
  };
  await Promise.all(Array.from({ length: Math.min(COPY_CONCURRENCY, files.length) }, worker));
  return files.length;
}

function temporarySibling(path: string): string {
  return `${path}${TEMPORARY_MARK}${process.pid}-${randomBytes(4).toString('hex')}`;
}

async function removeQuietly(path: string): Promise<void> {
  await rm(path, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }).catch(() => undefined);
}

/**
 * Seed `depsDirectory` from the store entry `key` and stamp it with `configHash`, before Vite loads
 * it. Returns whether it seeded. A missing entry, an existing cache, or any copy failure leaves Vite
 * to pre-bundle as usual; the copy lands in a temporary directory, so a half-copied cache is never
 * visible as `deps`.
 */
export async function seedFromStore(store: string, key: string, depsDirectory: string, configHash: string) {
  const entry = join(store, key);
  if (existsSync(depsDirectory) || !existsSync(join(entry, METADATA))) return false;
  const temporary = temporarySibling(depsDirectory);
  try {
    await copyTree(entry, temporary, METADATA);
    const metadata = JSON.parse(await readFile(join(temporary, METADATA), 'utf8')) as DepOptimizationMetadataFile;
    metadata.configHash = configHash;
    metadata.hash = viteHash(metadata.lockfileHash + configHash);
    await writeFile(join(temporary, METADATA), JSON.stringify(metadata, null, 2));
    await rename(temporary, depsDirectory);
    return true;
  } catch {
    await removeQuietly(temporary);
    return false;
  }
}

/**
 * Publish this snapshot's committed pre-bundle as store entry `key`, if Vite's own config hash in it
 * equals `expectedConfigHash`. Returns why it did or did not. A concurrent publisher of the same
 * entry may win the rename; the loser discards its copy. Older entries beyond `KEPT_ENTRIES` and
 * abandoned temporary copies are removed afterwards.
 */
export async function publishToStore(
  store: string,
  key: string,
  depsDirectory: string,
  expectedConfigHash: string,
  now = Date.now(),
): Promise<'published' | 'exists' | 'unverified' | 'failed'> {
  const entry = join(store, key);
  if (existsSync(join(entry, METADATA))) return 'exists';
  let metadata: DepOptimizationMetadataFile;
  try {
    metadata = JSON.parse(await readFile(join(depsDirectory, METADATA), 'utf8')) as DepOptimizationMetadataFile;
  } catch {
    return 'failed';
  }
  if (metadata.configHash !== expectedConfigHash) return 'unverified';
  const temporary = temporarySibling(entry);
  let result: 'published' | 'exists' | 'failed';
  try {
    await mkdir(store, { recursive: true });
    await copyTree(depsDirectory, temporary);
    await rename(temporary, entry);
    result = 'published';
  } catch {
    await removeQuietly(temporary);
    result = existsSync(join(entry, METADATA)) ? 'exists' : 'failed';
  }
  await pruneStore(store, now);
  return result;
}

/** Keep the newest `KEPT_ENTRIES` complete entries and drop abandoned temporary copies. */
export async function pruneStore(store: string, now = Date.now()): Promise<string[]> {
  let names: string[];
  try {
    names = await readdir(store);
  } catch {
    return [];
  }
  const entries: { path: string; modified: number; temporary: boolean }[] = [];
  for (const name of names) {
    const path = join(store, name);
    const modified = await stat(path).then(
      (stats) => stats.mtimeMs,
      () => undefined,
    );
    if (modified !== undefined) entries.push({ path, modified, temporary: name.includes(TEMPORARY_MARK) });
  }
  const complete = entries.filter((entry) => !entry.temporary).sort((a, b) => b.modified - a.modified);
  const removed = [
    ...complete.slice(KEPT_ENTRIES),
    ...entries.filter((entry) => entry.temporary && now - entry.modified > ABANDONED_COPY_MS),
  ].map((entry) => entry.path);
  for (const path of removed) await removeQuietly(path);
  return removed;
}

/**
 * The stable-dev plugin. Inert unless the stable-dev launcher passed a store in
 * `HOTSHEET_VITE_SHARED_DEPS_DIR`: Playwright, Vitest, and `npm run dev:hot` keep their own caches.
 */
export function stableDepsCachePlugin(environment: NodeJS.ProcessEnv = process.env): Plugin {
  const configured = nonBlank(environment.HOTSHEET_VITE_SHARED_DEPS_DIR);
  const store =
    environment.HOTSHEET_WEB_STABLE_DEV === '1' && configured !== undefined ? resolve(configured) : undefined;
  return {
    name: 'hotsheet-stable-deps-cache',
    // Runs after every environment and its plugins are resolved and before the server initializes
    // its environments, so the client optimizer has not loaded its cached metadata yet.
    async configureServer(server) {
      const listener = server.httpServer;
      if (store === undefined || !listener) return;
      const config = server.environments.client.config as unknown as HashedEnvironmentConfig;
      const input = viteConfigHashInput(config);
      const configHash = viteHash(input);
      const key = stableDepsCacheKey(config, input);
      const depsDirectory = join(config.cacheDir, 'deps');
      const started = performance.now();
      if (await seedFromStore(store, key, depsDirectory, configHash)) {
        server.config.logger.info(
          `Stable dev dependency pre-bundle reused from ${key} in ${Math.round(performance.now() - started)} ms (HS2-H3X4JB).`,
        );
        return;
      }
      // The explicit optimizer commits its pre-bundle before the server listens.
      listener.once('listening', () => {
        const publishing = performance.now();
        void publishToStore(store, key, depsDirectory, configHash).then((result) => {
          const elapsed = Math.round(performance.now() - publishing);
          const message = `Stable dev dependency pre-bundle ${key}: ${result} in ${elapsed} ms (HS2-H3X4JB).`;
          if (result === 'unverified' || result === 'failed') server.config.logger.warn(message);
          else server.config.logger.info(message);
        });
      });
    },
  };
}
