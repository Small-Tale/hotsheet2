import { spawn } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { copyFile, cp, mkdir, mkdtemp, readdir, readFile, rm, stat, symlink, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

import { nonBlank } from './non-blank.mjs';

const scriptRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
// HS2-RSZ3TW: top-level `tests` holds Playwright specs and harnesses that only the in-place Playwright
// Vite server loads; the snapshot never serves them.
const excludedTopLevel = new Set([
  'coverage',
  'dist',
  'node_modules',
  'playwright-report',
  'target',
  'test-results',
  'tests',
]);
/** Sibling unit tests (`*.test.ts`, `*.spec.tsx`, ...). No browser entry or Vite config imports one (HS2-RSZ3TW). */
const TEST_SOURCE = /\.(?:test|spec)\.[cm]?[jt]sx?$/;
/**
 * Concurrent file copies (HS2-RSZ3TW). `fs.cp` awaits each entry in turn; Windows pays tens of
 * milliseconds per new file, so a sequential walk of the web source took about 53 s there.
 */
const SNAPSHOT_COPY_CONCURRENCY = 32;

const SNAPSHOT_PREFIX = 'hotsheet-web-stable-';
const OWNER_FILE = '.stable-dev-owner.json';
/** An ownerless snapshot younger than this may still be starting up, so pruning leaves it alone. */
const OWNERLESS_GRACE_MS = 10 * 60 * 1000;

/**
 * Where snapshots live (HS2-ZJ6VN3). Not the OS temporary directory: macOS's daily `$TMPDIR` cleanup
 * deletes files not accessed for three days, and `fs.cp` clones keep each source file's old access time,
 * so every module Vite had not read yet (such as the lazily imported Dev Review entry) vanished from a
 * running snapshot and was served as `index.html`. The per-user cache directory is never swept that way.
 */
export function stableSnapshotParent(environment = process.env, platform = process.platform, home = homedir()) {
  // HS2-MVF6X3: a blank override counts as unset, so it falls through to the per-platform cache.
  const override = nonBlank(environment.HOTSHEET_WEB_STABLE_TEMP_ROOT);
  if (override !== undefined) return resolve(override);
  if (platform === 'darwin') return join(home, 'Library', 'Caches', 'hotsheet-web-stable');
  if (platform === 'win32')
    return join(environment.LOCALAPPDATA ?? join(home, 'AppData', 'Local'), 'hotsheet-web-stable');
  return join(environment.XDG_CACHE_HOME ?? join(home, '.cache'), 'hotsheet-web-stable');
}

function processIsAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error?.code === 'EPERM';
  }
}

/**
 * Remove snapshots whose owning stable-dev process is gone. Snapshots outside `$TMPDIR` are no longer
 * reclaimed by the OS, so a crashed or killed server would otherwise leave its copy behind forever.
 */
export async function pruneStaleSnapshots(parent, { isAlive = processIsAlive, now = Date.now() } = {}) {
  let entries;
  try {
    entries = await readdir(parent, { withFileTypes: true });
  } catch {
    return [];
  }
  const removed = [];
  for (const entry of entries) {
    if (!entry.isDirectory() || !entry.name.startsWith(SNAPSHOT_PREFIX)) continue;
    const path = join(parent, entry.name);
    let owner;
    try {
      owner = JSON.parse(await readFile(join(path, OWNER_FILE), 'utf8')).pid;
    } catch {
      owner = undefined;
    }
    if (Number.isInteger(owner) ? isAlive(owner) : now - (await stat(path)).mtimeMs < OWNERLESS_GRACE_MS) continue;
    await rm(path, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
    removed.push(path);
  }
  return removed;
}

/** Whether the snapshot copies this entry, by its path relative to the web source root. */
export function snapshotIncludes(relativePath, isDirectory) {
  const [firstSegment, secondSegment] = relativePath.split(sep);
  if (excludedTopLevel.has(firstSegment)) return false;
  // HS2-R7T9XB: the native package's ignored Rust output can dwarf the web source.
  // Keep adjacent native source and unrelated nested directories named target.
  if (firstSegment === 'src-tauri' && secondSegment === 'target') return false;
  return isDirectory || !TEST_SOURCE.test(relativePath);
}

async function forEachConcurrently(items, limit, action) {
  let next = 0;
  const worker = async () => {
    while (next < items.length) await action(items[next++]);
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
}

/**
 * Copy the included web source into an existing snapshot directory (HS2-RSZ3TW): list the tree,
 * create its directories, then copy files a bounded number at a time. Symbolic links keep
 * `fs.cp`'s handling. Returns what it copied, for tests and diagnostics.
 */
export async function copySnapshotSource(sourceRoot, snapshotRoot, { concurrency = SNAPSHOT_COPY_CONCURRENCY } = {}) {
  const directories = [];
  const files = [];
  const links = [];
  for (let pending = ['']; pending.length;) {
    const directory = pending.pop();
    for (const entry of await readdir(join(sourceRoot, directory), { withFileTypes: true })) {
      const path = directory ? join(directory, entry.name) : entry.name;
      if (!snapshotIncludes(path, entry.isDirectory())) continue;
      if (entry.isDirectory()) {
        directories.push(path);
        pending.push(path);
      } else if (entry.isSymbolicLink()) links.push(path);
      else if (entry.isFile()) files.push(path);
    }
  }
  // Parents are listed before their children, so each directory's parent already exists.
  for (const directory of directories) await mkdir(join(snapshotRoot, directory));
  await forEachConcurrently(files, concurrency, (path) => copyFile(join(sourceRoot, path), join(snapshotRoot, path)));
  for (const path of links) await cp(join(sourceRoot, path), join(snapshotRoot, path));
  return { files: files.length, directories: directories.length, links: links.length };
}

export async function createStableSnapshot(
  sourceRoot = scriptRoot,
  temporaryRoot = stableSnapshotParent(),
  ownerPid = process.pid,
) {
  await mkdir(temporaryRoot, { recursive: true });
  const snapshotRoot = await mkdtemp(join(temporaryRoot, SNAPSHOT_PREFIX));
  try {
    // Record the owner first so a concurrent pruner never mistakes a snapshot being copied for an orphan.
    await writeFile(join(snapshotRoot, OWNER_FILE), JSON.stringify({ pid: ownerPid }));
    await copySnapshotSource(sourceRoot, snapshotRoot);
    await symlink(resolve(sourceRoot, 'node_modules'), resolve(snapshotRoot, 'node_modules'), 'dir');
    // Windows runners may supply an 8.3 short TEMP path. Vite refuses any file path containing
    // `~` before its allow-list check, so expand short names before spawning Vite.
    return realpathSync.native(snapshotRoot);
  } catch (error) {
    await rm(snapshotRoot, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
    throw error;
  }
}

export async function removeStableSnapshot(snapshotRoot) {
  await rm(snapshotRoot, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}

export function stableDevEnvironment(sourceRoot, snapshotRoot, environment = process.env) {
  // HS2-MVF6X3: `??` kept an empty root, which the bridges then resolved against the working directory.
  const repoRoot = nonBlank(environment.HOTSHEET_REPO_ROOT) ?? resolve(sourceRoot, '../..');
  return {
    ...environment,
    HOTSHEET_REPO_ROOT: repoRoot,
    HOTSHEET_WEB_STABLE_DEV: '1',
    HOTSHEET_VITE_CACHE_DIR: resolve(snapshotRoot, '.vite-cache'),
    HOTSHEET_VITE_SHARED_DEPS_DIR: stableDepsStore(snapshotRoot, environment),
  };
}

/**
 * The shared store of verified dependency pre-bundles that every snapshot seeds its private cache
 * from (HS2-H3X4JB): `${HOTSHEET_WEB_STABLE_DEPS_CACHE}` unless blank, else `vite-deps` beside the
 * snapshots. Snapshot pruning only removes `hotsheet-web-stable-*` directories, so it keeps the store.
 */
export function stableDepsStore(snapshotRoot, environment = process.env) {
  return resolve(nonBlank(environment.HOTSHEET_WEB_STABLE_DEPS_CACHE) ?? join(dirname(snapshotRoot), 'vite-deps'));
}

/** The web source to snapshot: `${HOTSHEET_WEB_STABLE_SOURCE_ROOT}` unless blank (HS2-MVF6X3), else this package. */
export function stableSourceRoot(environment = process.env) {
  return resolve(nonBlank(environment.HOTSHEET_WEB_STABLE_SOURCE_ROOT) ?? scriptRoot);
}

export async function runStableDev({
  sourceRoot = stableSourceRoot(),
  temporaryRoot = stableSnapshotParent(),
  viteArguments = process.argv.slice(2),
  environment = process.env,
  processHost = process,
  createSnapshot = createStableSnapshot,
  removeSnapshot = removeStableSnapshot,
  pruneSnapshots = pruneStaleSnapshots,
  spawnChild = spawn,
  log = console.log,
  timers = globalThis,
  parentIsAlive = processIsAlive,
  stdin = process.stdin,
  parentCheckMs = 1000,
  forceKillAfterMs = 5000,
} = {}) {
  const traceStartup = environment.HOTSHEET_STABLE_DEV_TRACE_STARTUP === '1';
  const started = traceStartup ? performance.now() : 0;
  const startupStage = (stage) => {
    if (traceStartup) log(`Stable dev startup ${stage} at +${Math.round(performance.now() - started)}ms`);
  };
  let stoppingSignal;
  let snapshotRoot;
  let child;
  let forceKill;
  const stop = (signal) => {
    if (stoppingSignal) return;
    stoppingSignal = signal;
    if (!child) return;
    child.kill(signal);
    // A Vite child that ignores the signal must not outlive this launcher (HS2-4SSWV5).
    forceKill = timers.setTimeout(() => child.kill('SIGKILL'), forceKillAfterMs);
    forceKill?.unref?.();
  };
  const signalHandlers = new Map();
  for (const signal of ['SIGINT', 'SIGTERM']) {
    const handler = () => stop(signal);
    signalHandlers.set(signal, handler);
    processHost.on(signal, handler);
  }
  // When the process that started this launcher dies without signalling it (a killed test
  // runner or terminal), the OS reparents it. Notice that with a local-only check — no network
  // request — and shut Vite down instead of serving forever as an orphan (HS2-4SSWV5).
  const originalParent = processHost.ppid;
  const parentWatch =
    Number.isInteger(originalParent) && originalParent > 1
      ? timers.setInterval(() => {
          if (processHost.ppid !== originalParent || !parentIsAlive(originalParent)) stop('SIGTERM');
        }, parentCheckMs)
      : undefined;
  parentWatch?.unref?.();
  const onStdinEnd = () => stop('SIGTERM');
  const ownedStdin = environment.HOTSHEET_STABLE_DEV_OWNED_STDIN === '1';
  if (ownedStdin) {
    stdin.on('end', onStdinEnd);
    stdin.on('close', onStdinEnd);
    stdin.resume();
  }

  try {
    startupStage('pruning snapshots');
    await pruneSnapshots(temporaryRoot).catch(() => []);
    startupStage('copying snapshot');
    snapshotRoot = await createSnapshot(sourceRoot, temporaryRoot);
    startupStage('snapshot ready');
    if (stoppingSignal) return stoppingSignal === 'SIGINT' ? 130 : 143;

    const viteEntry = resolve(sourceRoot, 'node_modules/vite/bin/vite.js');
    startupStage('requesting Vite process');
    child = spawnChild(processHost.execPath, [viteEntry, '--host', '127.0.0.1', ...viteArguments], {
      cwd: snapshotRoot,
      env: stableDevEnvironment(sourceRoot, snapshotRoot, environment),
      // An owned stdin is this launcher's lifeline, not Vite's input. On Windows, a child given the
      // same pipe while this process has a read pending on it blocks before Vite ever listens
      // (HS2-C4AK2J), so Vite gets no stdin then. A terminal's stdin still reaches Vite's shortcuts.
      stdio: ownedStdin ? ['ignore', 'inherit', 'inherit'] : 'inherit',
    });
    if (traceStartup) child.once('spawn', () => startupStage('Vite process started'));

    log(`Stable dev snapshot: ${snapshotRoot}`);
    log('Workspace edits will be visible after this command is restarted.');

    const result = await new Promise((resolveClose, rejectClose) => {
      child.once('error', rejectClose);
      child.once('close', (code, signal) => resolveClose({ code, signal }));
    });
    const exitSignal = stoppingSignal ?? result.signal;
    return result.code ?? (exitSignal === 'SIGINT' ? 130 : 143);
  } finally {
    if (parentWatch !== undefined) timers.clearInterval(parentWatch);
    if (ownedStdin) {
      stdin.off('end', onStdinEnd);
      stdin.off('close', onStdinEnd);
      stdin.pause();
    }
    if (forceKill !== undefined) timers.clearTimeout(forceKill);
    try {
      if (snapshotRoot) await removeSnapshot(snapshotRoot);
    } finally {
      for (const [signal, handler] of signalHandlers) processHost.off(signal, handler);
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = await runStableDev();
}
