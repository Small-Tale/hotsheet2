import { EventEmitter } from 'node:events';
import { lstat, mkdir, mkdtemp, readdir, readFile, stat, symlink, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

import { scanBrowserDependencies, STABLE_DEV_BROWSER_ENTRIES } from '../src/browser-dependency-scan.ts';
import {
  copySnapshotSource,
  createStableSnapshot,
  pruneStaleSnapshots,
  removeStableSnapshot,
  runStableDev,
  stableDepsStore,
  stableDevEnvironment,
  stableSnapshotParent,
  stableSourceRoot,
} from './stable-dev.mjs';

const cleanup = [];
afterEach(async () => {
  await Promise.all(cleanup.splice(0).map((path) => removeStableSnapshot(path)));
});

describe('stable dev snapshot', () => {
  it('copies source once, excludes generated output, and shares installed dependencies', async () => {
    const source = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-source-'));
    cleanup.push(source);
    await mkdir(resolve(source, 'src'));
    await mkdir(resolve(source, 'node_modules'));
    await mkdir(resolve(source, 'dist'));
    await mkdir(resolve(source, 'target'));
    await writeFile(resolve(source, 'src/main.ts'), 'before');
    await writeFile(resolve(source, 'dist/generated.js'), 'excluded');
    await writeFile(resolve(source, 'target/generated'), 'excluded');

    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-parent-'));
    cleanup.push(parent);
    const snapshot = await createStableSnapshot(source, resolve(parent, 'nested'), 4242);
    cleanup.push(snapshot);
    // The owner is recorded so a later startup can prune this snapshot once its process is gone.
    expect(JSON.parse(await readFile(resolve(snapshot, '.stable-dev-owner.json'), 'utf8'))).toEqual({ pid: 4242 });
    await writeFile(resolve(source, 'src/main.ts'), 'after');

    expect(await readFile(resolve(snapshot, 'src/main.ts'), 'utf8')).toBe('before');
    expect((await lstat(resolve(snapshot, 'node_modules'))).isSymbolicLink()).toBe(true);
    await expect(stat(resolve(snapshot, 'dist'))).rejects.toMatchObject({ code: 'ENOENT' });
    await expect(stat(resolve(snapshot, 'target'))).rejects.toMatchObject({ code: 'ENOENT' });
  });

  it('HS2-R7T9XB excludes native build output while retaining adjacent and unrelated source', async () => {
    const source = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-native-source-'));
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-native-parent-'));
    cleanup.push(source, parent);
    const files = {
      'src-tauri/target/native-release/artifact': 'generated native binary',
      'src-tauri/target/native-harness/artifact': 'generated native harness',
      'src-tauri/src/main.rs': 'native application source',
      'src-tauri/Cargo.toml': 'native manifest',
      'src-tauri/targeting.rs': 'adjacent source',
      'src/target/source.ts': 'ordinary nested source',
      'src-tauri/fixtures/target/source.rs': 'ordinary native fixture source',
    };
    await mkdir(resolve(source, 'node_modules'));
    for (const [path, body] of Object.entries(files)) {
      await mkdir(resolve(source, path, '..'), { recursive: true });
      await writeFile(resolve(source, path), body);
    }

    const snapshot = await createStableSnapshot(source, parent);
    await expect(stat(resolve(snapshot, 'src-tauri/target'))).rejects.toMatchObject({ code: 'ENOENT' });
    for (const [path, body] of Object.entries(files)) {
      if (!path.startsWith('src-tauri/target/')) expect(await readFile(resolve(snapshot, path), 'utf8')).toBe(body);
    }
    expect((await lstat(resolve(snapshot, 'node_modules'))).isSymbolicLink()).toBe(true);
  });

  it('HS2-RSZ3TW leaves tests out and copies every other file concurrently', async () => {
    const source = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-tests-source-'));
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-tests-parent-'));
    cleanup.push(source, parent);
    const kept = {
      'index.html': 'entry',
      'src/main.tsx': 'app',
      'src/test-support.ts': 'a module whose name only mentions test',
      'src/contest.test-data.json': 'not a test module',
      'scripts/remify-css.mjs': 'config helper',
    };
    const excluded = [
      'src/main.test.tsx',
      'src/deep/nested/widget.spec.ts',
      'scripts/stable-dev.test.mjs',
      'scripts/tool.e2e.test.mjs',
      'tests/providers.spec.ts',
      'tests/collection-pass-harness.tsx',
    ];
    // Enough files in enough directories that the bounded pool runs many rounds.
    for (let index = 0; index < 120; index += 1) kept[`src/many/group-${index % 7}/file-${index}.ts`] = `${index}`;
    await mkdir(resolve(source, 'node_modules'));
    for (const [path, body] of [...Object.entries(kept), ...excluded.map((path) => [path, 'excluded'])]) {
      await mkdir(resolve(source, path, '..'), { recursive: true });
      await writeFile(resolve(source, path), body);
    }
    await symlink('main.tsx', resolve(source, 'src/main-link.tsx'));

    const snapshot = await createStableSnapshot(source, parent);
    for (const [path, body] of Object.entries(kept)) expect(await readFile(resolve(snapshot, path), 'utf8')).toBe(body);
    for (const path of excluded) await expect(stat(resolve(snapshot, path))).rejects.toMatchObject({ code: 'ENOENT' });
    await expect(stat(resolve(snapshot, 'tests'))).rejects.toMatchObject({ code: 'ENOENT' });
    expect((await lstat(resolve(snapshot, 'src/main-link.tsx'))).isSymbolicLink()).toBe(true);
    expect(await readFile(resolve(snapshot, 'src/main-link.tsx'), 'utf8')).toBe('app');

    // A pool of one copies the same set as the default pool; directories holding only tests stay empty.
    const sequential = await mkdtemp(resolve(parent, 'sequential-'));
    expect(await copySnapshotSource(source, sequential, { concurrency: 1 })).toEqual({
      files: Object.keys(kept).length,
      directories: 12,
      links: 1,
    });
  });

  it('HS2-RSZ3TW serves no test module from the real browser import graph', () => {
    const webRoot = resolve(import.meta.dirname, '..');
    const reached = [];
    // The scan records every bare package it reaches; a relative test-module import would be in the graph.
    scanBrowserDependencies(webRoot, STABLE_DEV_BROWSER_ENTRIES, [], (file) => reached.push(file));
    expect(reached.length).toBeGreaterThan(100);
    expect(reached.filter((file) => /\.(?:test|spec)\.[cm]?[jt]sx?$|[\\/]tests[\\/]/.test(file))).toEqual([]);
  });

  it('keeps snapshots out of the swept OS temporary directory (HS2-ZJ6VN3)', () => {
    expect(stableSnapshotParent({}, 'darwin', '/Users/dev')).toBe(
      join('/Users/dev', 'Library', 'Caches', 'hotsheet-web-stable'),
    );
    expect(stableSnapshotParent({}, 'linux', '/home/dev')).toBe(join('/home/dev', '.cache', 'hotsheet-web-stable'));
    expect(stableSnapshotParent({ XDG_CACHE_HOME: '/cache' }, 'linux', '/home/dev')).toBe(
      join('/cache', 'hotsheet-web-stable'),
    );
    expect(stableSnapshotParent({ LOCALAPPDATA: '/local' }, 'win32', '/users/dev')).toBe(
      join('/local', 'hotsheet-web-stable'),
    );
    expect(stableSnapshotParent({ HOTSHEET_WEB_STABLE_TEMP_ROOT: '/override' }, 'darwin', '/Users/dev')).toBe(
      resolve('/override'),
    );
  });

  it('HS2-MVF6X3 treats blank path overrides as unset and uses any other value as given', () => {
    const webRoot = resolve(import.meta.dirname, '..');
    for (const blank of [undefined, '', ' ', '\t\n ']) {
      expect(stableSnapshotParent({ HOTSHEET_WEB_STABLE_TEMP_ROOT: blank }, 'linux', '/home/dev')).toBe(
        join('/home/dev', '.cache', 'hotsheet-web-stable'),
      );
      expect(stableSourceRoot({ HOTSHEET_WEB_STABLE_SOURCE_ROOT: blank })).toBe(webRoot);
      expect(
        stableDevEnvironment('/work/hotsheet2/clients/web', '/s', { HOTSHEET_REPO_ROOT: blank }).HOTSHEET_REPO_ROOT,
      ).toBe(resolve('/work/hotsheet2'));
    }
    expect(stableSnapshotParent({ HOTSHEET_WEB_STABLE_TEMP_ROOT: 'rel/temp' }, 'linux', '/home/dev')).toBe(
      resolve('rel/temp'),
    );
    expect(stableSnapshotParent({ HOTSHEET_WEB_STABLE_TEMP_ROOT: '/abs/temp' }, 'linux', '/home/dev')).toBe(
      resolve('/abs/temp'),
    );
    expect(stableSourceRoot({ HOTSHEET_WEB_STABLE_SOURCE_ROOT: 'rel/web' })).toBe(resolve('rel/web'));
    expect(stableSourceRoot({ HOTSHEET_WEB_STABLE_SOURCE_ROOT: '/abs/web' })).toBe(resolve('/abs/web'));
    // The repository root is passed through unchanged, as before; the bridges resolve it.
    expect(stableDevEnvironment('/w/clients/web', '/s', { HOTSHEET_REPO_ROOT: 'rel/repo' }).HOTSHEET_REPO_ROOT).toBe(
      'rel/repo',
    );
    expect(stableDevEnvironment('/w/clients/web', '/s', { HOTSHEET_REPO_ROOT: '/abs/repo' }).HOTSHEET_REPO_ROOT).toBe(
      '/abs/repo',
    );
  });

  it('prunes only snapshots whose owner is gone or that never recorded one', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-web-prune-'));
    cleanup.push(parent);
    const make = async (name, owner, ageMs = 0) => {
      const path = resolve(parent, name);
      await mkdir(path);
      if (owner !== undefined) await writeFile(resolve(path, '.stable-dev-owner.json'), JSON.stringify({ pid: owner }));
      const when = new Date(Date.now() - ageMs);
      await utimes(path, when, when);
      return path;
    };
    await make('hotsheet-web-stable-live', 100);
    await make('hotsheet-web-stable-dead', 200);
    await make('hotsheet-web-stable-starting', undefined);
    await make('hotsheet-web-stable-orphan', undefined, 60 * 60 * 1000);
    await make('unrelated-directory', 200);
    const removed = await pruneStaleSnapshots(parent, { isAlive: (pid) => pid === 100 });
    expect(removed.map((path) => basename(path)).sort()).toEqual([
      'hotsheet-web-stable-dead',
      'hotsheet-web-stable-orphan',
    ]);
    expect((await readdir(parent)).sort()).toEqual([
      'hotsheet-web-stable-live',
      'hotsheet-web-stable-starting',
      'unrelated-directory',
    ]);
    // A missing parent is not an error: there is simply nothing to prune yet.
    expect(await pruneStaleSnapshots(resolve(parent, 'missing'))).toEqual([]);
  });

  /** Deterministic timers plus a fake Vite child for the shutdown paths (HS2-4SSWV5). */
  function shutdownHarness({ ppid = 500, ownedStdin = false, traceStartup = false } = {}) {
    const intervals = new Map(),
      timeouts = new Map();
    let next = 0;
    const timers = {
      setInterval: (callback) => {
        next += 1;
        intervals.set(next, callback);
        return next;
      },
      clearInterval: (id) => intervals.delete(id),
      setTimeout: (callback) => {
        next += 1;
        timeouts.set(next, callback);
        return next;
      },
      clearTimeout: (id) => timeouts.delete(id),
    };
    const processHost = Object.assign(new EventEmitter(), { ppid, execPath: 'node' });
    const stdin = Object.assign(new EventEmitter(), { resumed: false });
    stdin.resume = () => (stdin.resumed = true);
    stdin.pause = () => (stdin.resumed = false);
    let parentAlive = true;
    const child = Object.assign(new EventEmitter(), { signals: [] });
    child.kill = (signal) => {
      child.signals.push(signal);
      return true;
    };
    let started;
    const spawnOptions = [];
    const logs = [];
    const childStarted = new Promise((resolveStarted) => {
      started = resolveStarted;
    });
    const running = runStableDev({
      sourceRoot: '/work/web',
      temporaryRoot: '/tmp/runtime',
      environment: {
        ...(ownedStdin ? { HOTSHEET_STABLE_DEV_OWNED_STDIN: '1' } : {}),
        ...(traceStartup ? { HOTSHEET_STABLE_DEV_TRACE_STARTUP: '1' } : {}),
      },
      processHost,
      stdin,
      parentIsAlive: () => parentAlive,
      timers,
      createSnapshot: async () => '/tmp/runtime/hotsheet-web-stable-test',
      removeSnapshot: async () => undefined,
      pruneSnapshots: async () => [],
      spawnChild: (_command, _arguments, options) => {
        spawnOptions.push(options);
        started();
        return child;
      },
      log: (line) => logs.push(line),
    });
    return {
      running,
      childStarted,
      logs,
      spawnOptions,
      child,
      processHost,
      stdin,
      intervals,
      timeouts,
      parentDies: () => (parentAlive = false),
    };
  }

  it('HS2-XB6R9V traces startup phase timing only when opted in', async () => {
    for (const traceStartup of [false, true]) {
      const harness = shutdownHarness({ traceStartup });
      await harness.childStarted;
      harness.child.emit('spawn');
      harness.child.emit('close', 0, null);
      await expect(harness.running).resolves.toBe(0);

      const trace = harness.logs.filter((line) => line.startsWith('Stable dev startup '));
      const milestones = [
        'pruning snapshots',
        'copying snapshot',
        'snapshot ready',
        'requesting Vite process',
        'Vite process started',
      ];
      expect(trace.map((line) => line.replace(/ at \+\d+ms$/, ''))).toEqual(
        traceStartup ? milestones.map((milestone) => `Stable dev startup ${milestone}`) : [],
      );
      const elapsed = trace.map((line) => Number(/ at \+(\d+)ms$/.exec(line)[1]));
      expect(elapsed).toEqual(elapsed.toSorted((left, right) => left - right));
    }
  });

  it('shuts Vite down when its parent disappears and force-kills a child that ignores SIGTERM', async () => {
    const harness = shutdownHarness();
    await harness.childStarted;
    expect(harness.intervals.size).toBe(1);
    const [check] = harness.intervals.values();
    check();
    expect(harness.child.signals).toEqual([], 'the parent is still alive');
    harness.processHost.ppid = 1;
    check();
    check();
    expect(harness.child.signals).toEqual(['SIGTERM']);
    const [force] = harness.timeouts.values();
    force();
    expect(harness.child.signals).toEqual(['SIGTERM', 'SIGKILL']);
    harness.child.emit('close', null, 'SIGKILL');
    expect(await harness.running).toBe(143);
    expect(harness.intervals.size).toBe(0);
    expect(harness.timeouts.size).toBe(0);
  });

  it('notices Windows-style parent death without a ppid change (HS2-XP3Y4D)', async () => {
    const harness = shutdownHarness();
    await harness.childStarted;
    harness.parentDies();
    [...harness.intervals.values()][0]();
    expect(harness.child.signals).toEqual(['SIGTERM']);
    harness.child.emit('close', null, 'SIGTERM');
    expect(await harness.running).toBe(143);
  });

  it('closes an owned pipe gracefully before the Windows parent force exits (HS2-XP3Y4D)', async () => {
    const harness = shutdownHarness({ ownedStdin: true });
    await harness.childStarted;
    expect(harness.stdin.resumed).toBe(true);
    // HS2-C4AK2J: Vite never shares the owned lifeline pipe; on Windows it blocked before listening.
    expect(harness.spawnOptions.map((options) => options.stdio)).toEqual([['ignore', 'inherit', 'inherit']]);
    harness.stdin.emit('end');
    expect(harness.child.signals).toEqual(['SIGTERM']);
    harness.child.emit('close', null, 'SIGTERM');
    expect(await harness.running).toBe(143);
    expect(harness.stdin.listenerCount('end')).toBe(0);
  });

  it('cancels the force kill when Vite exits promptly after a signal', async () => {
    const harness = shutdownHarness();
    await harness.childStarted;
    harness.processHost.emit('SIGINT');
    expect(harness.child.signals).toEqual(['SIGINT']);
    expect(harness.timeouts.size).toBe(1);
    harness.child.emit('close', null, 'SIGINT');
    expect(await harness.running).toBe(130);
    expect(harness.timeouts.size).toBe(0);
    expect(harness.child.signals).toEqual(['SIGINT']);
  });

  it('does not watch a parent it never had', async () => {
    const harness = shutdownHarness({ ppid: 1 });
    await harness.childStarted;
    expect(harness.intervals.size).toBe(0);
    // Without an owned lifeline, a terminal's stdin still reaches Vite's shortcuts (HS2-C4AK2J).
    expect(harness.spawnOptions.map((options) => options.stdio)).toEqual(['inherit']);
    harness.child.emit('close', 0, null);
    expect(await harness.running).toBe(0);
  });

  it('preserves the original repository root for every snapshot-side bridge', () => {
    const environment = stableDevEnvironment('/work/hotsheet2/clients/web', '/tmp/stable-snapshot', {});
    expect(environment.HOTSHEET_REPO_ROOT).toBe(resolve('/work/hotsheet2'));
    expect(environment.HOTSHEET_WEB_STABLE_DEV).toBe('1');
    expect(environment.HOTSHEET_VITE_CACHE_DIR).toBe(resolve('/tmp/stable-snapshot/.vite-cache'));

    const overridden = stableDevEnvironment('/snapshot/web', '/tmp/other-snapshot', {
      HOTSHEET_REPO_ROOT: '/real/repository',
      CARGO_TARGET_DIR: 'isolated build',
      HOTSHEET_VITE_CACHE_DIR: '/shared/cache-that-must-not-be-used',
    });
    expect(overridden.HOTSHEET_REPO_ROOT).toBe('/real/repository');
    expect(overridden.CARGO_TARGET_DIR).toBe('isolated build');
    expect(overridden.HOTSHEET_VITE_CACHE_DIR).toBe(resolve('/tmp/other-snapshot/.vite-cache'));
  });

  it('HS2-H3X4JB shares one verified pre-bundle store beside the snapshots, or the override', () => {
    const parent = resolve('/cache/hotsheet-web-stable');
    const snapshot = join(parent, 'hotsheet-web-stable-abc123');
    // Outside every snapshot, so it outlives one, under a name snapshot pruning never matches.
    expect(stableDevEnvironment('/work/web', snapshot, {}).HOTSHEET_VITE_SHARED_DEPS_DIR).toBe(
      join(parent, 'vite-deps'),
    );
    expect(stableDepsStore(snapshot, { HOTSHEET_WEB_STABLE_DEPS_CACHE: '/suite/deps' })).toBe(resolve('/suite/deps'));
    // HS2-MVF6X3's rule: a blank override counts as unset.
    for (const blank of [undefined, '', ' ', '\t\n '])
      expect(stableDepsStore(snapshot, { HOTSHEET_WEB_STABLE_DEPS_CACHE: blank })).toBe(join(parent, 'vite-deps'));
  });

  it('awaits and removes a snapshot when shutdown arrives during startup', async () => {
    const processHost = new EventEmitter();
    processHost.execPath = '/test/node';
    let finishSnapshot;
    const snapshotReady = new Promise((resolveReady) => {
      finishSnapshot = resolveReady;
    });
    let announceRemoval;
    const removalStarted = new Promise((resolveStarted) => {
      announceRemoval = resolveStarted;
    });
    let finishRemoval;
    const removalFinished = new Promise((resolveFinished) => {
      finishRemoval = resolveFinished;
    });
    const removed = [];
    const running = runStableDev({
      sourceRoot: '/work/web',
      temporaryRoot: '/tmp/runtime',
      environment: {},
      processHost,
      createSnapshot: async () => {
        await snapshotReady;
        return '/tmp/runtime/hotsheet-web-stable-test';
      },
      removeSnapshot: async (path) => {
        removed.push(path);
        announceRemoval();
        await removalFinished;
      },
      spawnChild: () => {
        throw new Error('Vite must not start after shutdown begins.');
      },
      log: () => undefined,
    });
    let settled = false;
    void running.finally(() => {
      settled = true;
    });

    processHost.emit('SIGTERM');
    finishSnapshot();
    await removalStarted;

    expect(settled).toBe(false);
    finishRemoval();
    await expect(running).resolves.toBe(143);
    expect(removed).toEqual(['/tmp/runtime/hotsheet-web-stable-test']);
    expect(processHost.listenerCount('SIGINT')).toBe(0);
    expect(processHost.listenerCount('SIGTERM')).toBe(0);
  });
});
