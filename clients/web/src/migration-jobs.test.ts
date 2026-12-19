import { randomUUID } from 'node:crypto';
import { EventEmitter } from 'node:events';
import { mkdtemp, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { describe, expect, it, vi } from 'vitest';

import {
  CHECKPOINT_REREAD_INTERVAL_MS,
  type DirectoryWatcher,
  MigrationJobs,
  type MigrationOwner,
  nativeWatchDirectory,
  type WatchDirectory,
} from './migration-jobs';
import {
  acceptMigrationJob,
  migrationCounter,
  type MigrationJob,
  migrationPercent,
  type MigrationProgress,
} from './migration-progress';
import { lineDecoder, parseGitProgress, parseMigrationProgress } from './migration-stream';
import { defined } from './test-defined';

function memoryLocks() {
  const held = new Set<string>();
  return {
    crash: () => {
      held.clear();
    },
    lock: async (paths: string[]) => {
      if (paths.some((path) => held.has(path))) throw new Error('Another project already owns this repository.');
      paths.forEach((path) => held.add(path));
      return async () => {
        paths.forEach((path) => held.delete(path));
      };
    },
  };
}

// HS2-FB7S5A: a migration owner releases its locks after its final checkpoint write.
function trackedMemoryLocks() {
  const { lock } = memoryLocks();
  const releases: Promise<void>[] = [];
  return {
    lock: async (paths: string[]) => {
      const release = await lock(paths);
      let markReleased = () => {};
      releases.push(
        new Promise<void>((done) => {
          markReleased = done;
        }),
      );
      return async () => {
        await release();
        markReleased();
      };
    },
    waitForReleases: () => Promise.all(releases),
  };
}

/** Matches the Rust `hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND` for real-stream tests. */
const REAL_WATCHER_TEST_BOUND_MS = 300_000;
const owner: MigrationOwner = {
  projectId: 'project-a',
  root: '/work/a',
  sourceIdentity: 'db-a',
  store: '/work/a.hs2',
  kind: 'import',
};

describe('durable migration owner transitions', () => {
  it('retries a transient Windows sharing denial without deleting the durable checkpoint (HS2-XRFNWH)', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-replace-'));
    const locks = memoryLocks();
    let finish = () => {};
    const gate = new Promise<void>((done) => {
      finish = done;
    });
    let denied = 0;
    const replace: typeof rename = async (temporary, destination) => {
      if (await readFile(destination, 'utf8').catch(() => undefined)) {
        if (denied++ < 2) {
          const error = new Error('destination is open') as NodeJS.ErrnoException;
          error.code = 'EPERM';
          throw error;
        }
      }
      await rename(temporary, destination);
    };
    const jobs = new MigrationJobs(
      directory,
      async () => {
        await gate;
        return undefined;
      },
      undefined,
      locks.lock,
      undefined,
      undefined,
      replace,
    );
    try {
      const started = await jobs.start(owner);
      const previous = JSON.parse(await readFile(resolve(directory, `${started.id}.json`), 'utf8')) as MigrationJob;
      expect(previous.status).toBe('running');
      finish();
      let terminal = await jobs.watch(owner.root, started.revision);
      while (terminal?.status === 'running') terminal = await jobs.watch(owner.root, terminal.revision);
      expect(terminal?.status).toBe('succeeded');
      expect(denied).toBe(3);
      const durable = JSON.parse(await readFile(resolve(directory, `${started.id}.json`), 'utf8')) as MigrationJob;
      expect(durable.status).toBe('succeeded');
      expect(durable.attempt).toBe(started.attempt);
      expect((await readdir(directory)).filter((name) => name.endsWith('.tmp'))).toEqual([]);
      expect((await jobs.start(owner)).attempt).toBe(started.attempt);
    } finally {
      finish();
      await jobs.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('stops retrying a persistent replacement denial and removes only the temporary file (HS2-XRFNWH)', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-replace-denied-'));
    const locks = memoryLocks();
    const runner = vi.fn(async () => undefined);
    const denied = vi.fn(async () => {
      const error = new Error('destination remains open') as NodeJS.ErrnoException;
      error.code = 'EPERM';
      throw error;
    });
    const jobs = new MigrationJobs(directory, runner, undefined, locks.lock, undefined, undefined, denied);
    try {
      await expect(jobs.start(owner)).rejects.toMatchObject({ code: 'EPERM' });
      expect(denied).toHaveBeenCalledTimes(8);
      expect(runner).not.toHaveBeenCalled();
      expect(await readdir(directory)).toEqual([]);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('deduplicates starts, rejects competing destinations, replays revisions, and survives subscriber disconnect', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-jobs-'));
    let progress: (event: MigrationProgress) => void = () => {},
      finish = () => {};
    const runner = vi.fn(async (_job, publish) => {
      progress = publish;
      await new Promise<void>((resolveDone) => {
        finish = resolveDone;
      });
      return undefined;
    });
    const locks = trackedMemoryLocks(),
      jobs = new MigrationJobs(directory, runner, undefined, locks.lock);
    try {
      const first = await jobs.start(owner),
        duplicate = await jobs.start(owner);
      expect(duplicate.attempt).toBe(first.attempt);
      expect(runner).toHaveBeenCalledTimes(1);
      await expect(jobs.start({ ...owner, store: '/other.hs2' })).rejects.toThrow(/already/);
      await expect(jobs.start({ ...owner, root: '/work/b', projectId: 'b' })).rejects.toThrow(/Another project/);
      const abort = new AbortController(),
        waiting = jobs.watch(owner.root, first.revision, abort.signal);
      abort.abort();
      expect((await waiting)?.status).toBe('running');
      const next = jobs.watch(owner.root, first.revision);
      progress({ version: 1, phase: 'copy_database', completed: 50, total: 100, unit: 'bytes' });
      const measured = await next;
      expect(measured?.revision).toBeGreaterThan(first.revision);
      expect(measured?.progress.completed).toBe(50);
      finish();
      let terminal = await jobs.watch(owner.root, measured!.revision);
      while (terminal?.status === 'running') terminal = await jobs.watch(owner.root, terminal.revision);
      expect(terminal?.status).toBe('succeeded');
      const durable = JSON.parse(await readFile(resolve(directory, `${first.id}.json`), 'utf8')) as MigrationJob;
      // Terminal status is durable before subscribers observe it.
      expect(durable.attempt).toBe(first.attempt);
      expect(durable.status).toBe('succeeded');
      const late = acceptMigrationJob(terminal, first);
      expect(late).toEqual(terminal);
      expect(migrationPercent(measured!.progress)).toBe(50);
      expect(migrationCounter({ version: 1, phase: 'empty', completed: 0, total: 0, unit: 'tickets' })).toBe(
        '0 of 0 tickets',
      );
      expect(migrationPercent({ version: 1, phase: 'unknown' })).toBeUndefined();
    } finally {
      finish();
      await locks.waitForReleases();
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('records which warnings a retry can resolve, durably, apart from diagnostics (HS2-22SYSB)', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-jobs-'));
    const runner = vi.fn(async (_job, publish: (event: MigrationProgress) => void) => {
      publish({
        version: 1,
        phase: 'import_tickets',
        warning: 'warning: unmapped HS1 status "other" (1); using Not Started',
      });
      publish({
        version: 1,
        phase: 'configure_tools',
        warning: 'AI-tool setup needs attention: synthetic',
        warningActionable: true,
      });
      // A repeat of either is recorded once.
      publish({
        version: 1,
        phase: 'configure_tools',
        warning: 'AI-tool setup needs attention: synthetic',
        warningActionable: true,
      });
      return undefined;
    });
    const locks = trackedMemoryLocks();
    const jobs = new MigrationJobs(directory, runner, undefined, locks.lock);
    try {
      const first = await jobs.start(owner);
      expect(first.actionableWarnings).toEqual([]);
      let terminal = await jobs.watch(owner.root, first.revision);
      while (terminal?.status === 'running') terminal = await jobs.watch(owner.root, terminal.revision);
      expect(terminal?.status).toBe('succeeded');
      expect(terminal?.warnings).toHaveLength(2);
      expect(terminal?.actionableWarnings).toEqual(['AI-tool setup needs attention: synthetic']);
      // A reload reads the same distinction back.
      const durable = JSON.parse(await readFile(resolve(directory, `${first.id}.json`), 'utf8')) as MigrationJob;
      expect(durable.actionableWarnings).toEqual(['AI-tool setup needs attention: synthetic']);
    } finally {
      await locks.waitForReleases();
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('retains failures, rejects stale retries, and reports a stopped owner as interrupted after restart', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-restart-'));
    const owners: MigrationJobs[] = [];
    try {
      const locks = memoryLocks(),
        jobs = new MigrationJobs(
          directory,
          async () => {
            throw new Error('Disk full');
          },
          undefined,
          locks.lock,
        );
      owners.push(jobs);
      const started = await jobs.start(owner);
      let failed = await jobs.watch(owner.root, started.revision);
      while (failed?.status === 'running') failed = await jobs.watch(owner.root, failed.revision);
      expect(failed?.error).toBe('Disk full');
      expect((await jobs.start(owner)).attempt).toBe(started.attempt);
      await expect(jobs.start(owner, 'old-attempt')).rejects.toThrow(/older/);
      const retried = await jobs.start(owner, started.attempt);
      expect(retried.attempt).not.toBe(started.attempt);
      expect(retried.revision).toBeGreaterThan(failed!.revision);
      let retryFailure = await jobs.watch(owner.root, retried.revision);
      while (retryFailure?.status === 'running') retryFailure = await jobs.watch(owner.root, retryFailure.revision);
      expect(retryFailure?.status).toBe('failed');
      expect(retryFailure?.error).toBe('Disk full');
      const another = new MigrationJobs(directory, async () => new Promise(() => {}), undefined, locks.lock);
      owners.push(another);
      const running = await another.start(owner, retried.attempt);
      locks.crash();
      const restarted = new MigrationJobs(
        directory,
        async () => undefined,
        () => false,
        locks.lock,
      );
      owners.push(restarted);
      const interrupted = await restarted.snapshot(owner.root);
      expect(interrupted?.status).toBe('interrupted');
      expect(interrupted?.revision).toBeGreaterThan(running.revision);
      const recovered = await restarted.start(owner, running.attempt);
      expect(recovered.attempt).not.toBe(running.attempt);
      // HS2-9Q6VKM: the recovered runner settles after `start` returns and then
      // writes its terminal checkpoint through a temporary file. Removing the
      // directory before that write lands raced it (ENOTEMPTY under load), so
      // observe the owner's terminal state; it is durable before subscribers see it.
      let settled = await restarted.watch(owner.root, recovered.revision);
      while (settled?.status === 'running') settled = await restarted.watch(owner.root, settled.revision);
      expect(settled?.status).toBe('succeeded');
    } finally {
      // Every owner's queued checkpoint writes finish before the directory goes.
      for (const migrationOwner of owners) await migrationOwner.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });
});

describe('migration ownership adversaries', () => {
  it('arbitrates independent owners loaded before either start and replays foreign revisions', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-two-owners-'));
    const locks = memoryLocks();
    let finish = () => {};
    const runner = vi.fn(
      async () =>
        new Promise<undefined>((done) => {
          finish = () => {
            done(undefined);
          };
        }),
    );
    // HS2-Z69ARD, HS2-E0185C: this case proves arbitration and revision replay, not OS
    // delivery, so the registries watch through an in-process stream the test drives
    // once the terminal checkpoint is durable. A real macOS FSEvents watcher was late
    // under gate load, and closing one blocks the event loop on a `fseventsd`
    // registration RPC, which ran this case past its timeout. The native watcher has
    // its own bounded smoke test below.
    const wakes: ((filename: string | null) => void)[] = [];
    const inProcessWatch: WatchDirectory = (_path, changed) => {
      wakes.push(changed);
      return Object.assign(new EventEmitter(), { close: () => {} });
    };
    const a = new MigrationJobs(directory, runner, undefined, locks.lock, undefined, inProcessWatch);
    const b = new MigrationJobs(directory, runner, undefined, locks.lock, undefined, inProcessWatch);
    try {
      await Promise.all([a.snapshot(owner.root), b.snapshot(owner.root)]);
      const starts = await Promise.allSettled([a.start(owner), b.start(owner)]);
      expect(starts.filter((start) => start.status === 'fulfilled')).toHaveLength(1);
      expect(runner).toHaveBeenCalledTimes(1);
      const [owning, foreign] = starts[0].status === 'fulfilled' ? [a, b] : [b, a];
      const current = (await owning.snapshot(owner.root))!;
      const changed = foreign.watch(owner.root, current.revision);
      finish();
      // Wait on state: the owner's terminal checkpoint is on disk.
      while ((await foreign.snapshot(owner.root))?.status === 'running') await owning.flush();
      for (const wake of wakes) wake(`${current.id}.json`);
      let terminal = await changed;
      while (terminal?.status === 'running') terminal = await foreign.watch(owner.root, terminal.revision);
      expect(terminal?.status).toBe('succeeded');
      expect(terminal?.revision).toBeGreaterThan(current.revision);
      expect((await foreign.start(owner)).attempt).toBe(current.attempt);
    } finally {
      finish();
      a.close();
      b.close();
      await a.flush();
      await b.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  // HS2-E0185C: the module's one real-stream smoke test (docs/test-quarantine.md,
  // "Native file-event latency"). It waits on ordered delivery, bounded like the Rust
  // REAL_STREAM_TEST_BOUND, because `fseventsd` can delay registration and delivery
  // for seconds under build load. A refused watcher (EMFILE, as under the Claude Code
  // sandbox) fails it at once.
  it(
    'delivers an atomically replaced checkpoint through the native directory watcher',
    async () => {
      const directory = await mkdtemp(resolve(tmpdir(), 'migration-native-watch-'));
      const replace = async (name: string) => {
        const destination = resolve(directory, name),
          temporary = `${destination}.${randomUUID()}.tmp`;
        await writeFile(temporary, '{}\n', { flag: 'wx' });
        await rename(temporary, destination);
      };
      const seen = new Set<string>();
      let refusal: Error | undefined,
        arrived = () => {};
      let watcher: DirectoryWatcher | undefined;
      try {
        watcher = nativeWatchDirectory(directory, (filename) => {
          if (filename) seen.add(filename);
          arrived();
        });
        watcher.on('error', (error) => {
          refusal = error;
          arrived();
        });
        // FSEvents registers its stream asynchronously and drops earlier changes, and
        // libuv discards any batch fseventsd flags as user- or kernel-dropped, so under
        // an fseventsd backlog a change on a live stream can be lost outright, not only
        // late (HS2-G64AHV). Replace a name again at the module's re-read interval until
        // the stream reports it; pacing also keeps the probe from flooding fseventsd
        // (an unpaced probe wrote hundreds of files per run).
        const replaceUntilReported = async (name: string) => {
          while (!seen.has(name)) {
            if (refusal) throw refusal;
            await replace(name);
            await new Promise<void>((done) => {
              const again = setTimeout(done, CHECKPOINT_REREAD_INTERVAL_MS);
              arrived = () => {
                if (!refusal && !seen.has(name)) return;
                clearTimeout(again);
                done();
              };
            });
          }
        };
        await replaceUntilReported('probe.json');
        await replaceUntilReported(`${'a'.repeat(64)}.json`);
        if (refusal) throw refusal;
      } finally {
        watcher?.close();
        await rm(directory, { recursive: true, force: true });
      }
    },
    REAL_WATCHER_TEST_BOUND_MS,
  );

  // HS2-R1KHPN: the shared watcher's real-stream smoke test (docs/test-quarantine.md,
  // "Native file-event latency"). A proven stream's bounded catch-up reads (HS2-ZFZCZ1)
  // can also resolve the poll, so the test records the names the native watcher reports
  // and requires the checkpoint's own name. libuv discards batches fseventsd flags as
  // dropped, so the owner's progress is re-sent at the re-read interval until reported
  // (as in HS2-G64AHV), never waiting the 300 s bound on one lost event.
  // A refused watcher (EMFILE, as under the Claude Code sandbox) fails it at once.
  it(
    'delivers a foreign checkpoint change through the shared native directory watcher',
    async () => {
      const directory = await mkdtemp(resolve(tmpdir(), 'migration-shared-native-watch-'));
      const locks = memoryLocks();
      let emit: (event: MigrationProgress) => void | Promise<void> = () => {};
      const a = new MigrationJobs(
        directory,
        async (_job, progress) => {
          emit = progress;
          return new Promise<undefined>(() => {});
        },
        undefined,
        locks.lock,
      );
      let refusal: Error | undefined;
      const reported = new Set<string>();
      let arrived = () => {};
      const observed: WatchDirectory = (path, changed) => {
        try {
          const watcher = nativeWatchDirectory(path, (filename) => {
            if (filename) reported.add(filename);
            changed(filename);
            arrived();
          });
          watcher.on('error', (error) => {
            refusal = error;
          });
          return watcher;
        } catch (error) {
          refusal = error as Error;
          throw error;
        }
      };
      const b = new MigrationJobs(directory, vi.fn(), undefined, locks.lock, undefined, observed);
      try {
        const current = await a.start(owner);
        // A first poll registers the shared stream; it may also wake on the owner's
        // start checkpoint, which fseventsd can still report after registration.
        const warmUp = new AbortController(),
          warming = b.watch(owner.root, current.revision, warmUp.signal, REAL_WATCHER_TEST_BOUND_MS);
        while (!b.foreignWatchLive) {
          if (refusal) throw refusal;
          await new Promise((done) => setTimeout(done, 5));
        }
        warmUp.abort();
        await warming;
        // The proven stream outlives that poll and must report the next checkpoint.
        const checkpoint = `${current.id}.json`;
        reported.clear();
        const waiting = b.watch(owner.root, current.revision, undefined, REAL_WATCHER_TEST_BOUND_MS);
        for (let sent = 1; !reported.has(checkpoint); sent++) {
          if (refusal) throw refusal;
          await emit({ version: 1, phase: 'reading_source', completed: sent });
          await a.flush();
          await new Promise<void>((done) => {
            const again = setTimeout(done, CHECKPOINT_REREAD_INTERVAL_MS);
            arrived = () => {
              if (!reported.has(checkpoint)) return;
              clearTimeout(again);
              done();
            };
          });
        }
        let changed = await waiting;
        while (changed?.revision === current.revision)
          changed = await b.watch(owner.root, current.revision, undefined, REAL_WATCHER_TEST_BOUND_MS);
        if (refusal) throw refusal;
        expect(b.foreignWatchLive).toBe(true);
        expect(changed?.revision).toBeGreaterThan(current.revision);
      } finally {
        b.close();
        await a.flush();
        await rm(directory, { recursive: true, force: true });
      }
    },
    REAL_WATCHER_TEST_BOUND_MS,
  );

  // HS2-D6TDWY: under full-suite load macOS FSEvents refuses new directory
  // watchers with EMFILE. A foreign watcher must degrade, never fail the long poll.
  async function foreignWatchThroughFailingWatcher(
    watchDirectory: WatchDirectory,
    beforeObserving: (finish: () => void, owner: MigrationJobs) => Promise<void>,
  ) {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-watch-fallback-'));
    const locks = memoryLocks();
    let finish = () => {};
    const runner = vi.fn(
      async () =>
        new Promise<undefined>((done) => {
          finish = () => {
            done(undefined);
          };
        }),
    );
    const a = new MigrationJobs(directory, runner, undefined, locks.lock);
    let installed = () => {};
    const subscribed = new Promise<void>((done) => {
      installed = done;
    });
    const b = new MigrationJobs(directory, runner, undefined, locks.lock, undefined, (path, changed) => {
      installed();
      return watchDirectory(path, changed);
    });
    try {
      const current = await a.start(owner);
      const changed = b.watch(owner.root, current.revision, undefined, 60_000);
      await subscribed;
      await beforeObserving(finish, a);
      let terminal = await changed;
      while (terminal?.status === 'running') terminal = await b.watch(owner.root, terminal.revision, undefined, 60_000);
      expect(terminal?.status).toBe('succeeded');
      expect(terminal?.attempt).toBe(current.attempt);
    } finally {
      finish();
      // Let the owner persist its terminal checkpoint so cleanup cannot race it.
      while ((await a.snapshot(owner.root))?.status === 'running') await a.flush();
      await a.flush();
      await rm(directory, { recursive: true, force: true });
    }
  }

  it('keeps a foreign long poll alive when the OS refuses a directory watcher at start', async () => {
    const refused = vi.fn<WatchDirectory>(() => {
      throw Object.assign(new Error('EMFILE: too many open files, watch'), { code: 'EMFILE' });
    });
    await foreignWatchThroughFailingWatcher(refused, async (finish) => {
      finish();
    });
    expect(refused).toHaveBeenCalled();
  });

  it('re-reads a change missed while a failed directory watcher degrades', async () => {
    const watchers: (EventEmitter & { close: () => void })[] = [];
    const silent: WatchDirectory = () => {
      const watcher = Object.assign(new EventEmitter(), { close: vi.fn() });
      watchers.push(watcher);
      return watcher;
    };
    await foreignWatchThroughFailingWatcher(silent, async (finish, a) => {
      // The foreign owner completes while the native watcher reports nothing;
      // its later error must re-read the durable checkpoint, not wait for idle.
      finish();
      let durable: MigrationJob | undefined;
      while (durable?.status !== 'succeeded') {
        await a.flush();
        durable = await a.snapshot(owner.root);
      }
      expect(watchers).toHaveLength(1);
      defined(watchers[0]).emit(
        'error',
        Object.assign(new Error('EMFILE: too many open files, watch'), { code: 'EMFILE' }),
      );
      expect(watchers[0]?.close).toHaveBeenCalled();
    });
  });

  // HS2-R1KHPN: FSEvents drops changes made before its stream registers. A change the
  // stream never reports still resolves the poll through a catch-up read, long before
  // the idle timeout, and the probe it wrote is removed again.
  it('resolves a foreign change the stream missed through a catch-up read, not the idle timeout', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-watch-catch-up-'));
    const locks = memoryLocks();
    let emit: (event: MigrationProgress) => void | Promise<void> = () => {};
    const a = new MigrationJobs(
      directory,
      async (_job, progress) => {
        emit = progress;
        return new Promise<undefined>(() => {});
      },
      undefined,
      locks.lock,
    );
    const unregistered = vi.fn<WatchDirectory>(() => Object.assign(new EventEmitter(), { close: vi.fn() }));
    const b = new MigrationJobs(directory, vi.fn(), undefined, locks.lock, undefined, unregistered);
    try {
      const current = await a.start(owner);
      const waiting = b.watch(owner.root, current.revision, undefined, 60_000);
      const probing = async () => (await readdir(directory)).some((name) => name.startsWith('.hotsheet-watch-probe.'));
      while (!(await probing())) await new Promise((done) => setImmediate(done));
      await b.snapshot(owner.root);
      await emit({ version: 1, phase: 'reading_source' });
      await a.flush();
      const started = Date.now();
      expect((await waiting)?.revision).toBeGreaterThan(current.revision);
      expect(Date.now() - started).toBeLessThan(30_000);
      expect(unregistered).toHaveBeenCalledTimes(1);
      b.close();
      while (await probing()) await new Promise((done) => setImmediate(done));
    } finally {
      await a.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  // HS2-ZFZCZ1 / HS2-6SX53X: a proven stream can still lose a change (a dropped FSEvents
  // batch, or libuv re-registering the process-wide stream). The bounded catch-up
  // cadence resolves the poll within a round or two, not at the idle timeout.
  it('resolves a foreign change a proven stream drops through the catch-up cadence, not the idle timeout', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-watch-dropped-'));
    const locks = memoryLocks();
    let emit: (event: MigrationProgress) => void | Promise<void> = () => {};
    const a = new MigrationJobs(
      directory,
      async (_job, progress) => {
        emit = progress;
        return new Promise<undefined>(() => {});
      },
      undefined,
      locks.lock,
    );
    const watchers: (EventEmitter & { close: () => void })[] = [];
    // Reports only probes: every checkpoint change is dropped.
    const dropping: WatchDirectory = (_path, changed) => {
      const watcher = Object.assign(new EventEmitter(), { close: vi.fn() });
      watchers.push(watcher);
      void (async () => {
        while (watchers.length === 1) {
          const probe = (await readdir(directory).catch(() => [])).find((name) =>
            name.startsWith('.hotsheet-watch-probe.'),
          );
          if (probe) {
            changed(probe);
            return;
          }
          await new Promise((done) => setImmediate(done));
        }
      })();
      return watcher;
    };
    const b = new MigrationJobs(directory, vi.fn(), undefined, locks.lock, undefined, dropping);
    try {
      const current = await a.start(owner);
      const warmUp = new AbortController(),
        warming = b.watch(owner.root, current.revision, warmUp.signal, 60_000);
      while (!b.foreignWatchLive) await new Promise((done) => setImmediate(done));
      warmUp.abort();
      await warming;
      // Change the checkpoint only after the poll's own reads (before and after
      // subscribing) have finished, so neither of them can see it.
      const snapshot = b.snapshot.bind(b);
      let reads = 0;
      vi.spyOn(b, 'snapshot').mockImplementation(async (root) => {
        const job = await snapshot(root);
        reads++;
        return job;
      });
      const waiting = b.watch(owner.root, current.revision, undefined, 60_000);
      while (reads < 2) await new Promise((done) => setImmediate(done));
      await emit({ version: 1, phase: 'reading_source' });
      await a.flush();
      const started = Date.now();
      expect((await waiting)?.revision).toBeGreaterThan(current.revision);
      expect(Date.now() - started).toBeLessThan(30_000);
      expect(reads).toBeGreaterThan(2);
      expect(b.foreignWatchLive).toBe(true);
      expect(watchers).toHaveLength(1);
    } finally {
      b.close();
      await a.flush();
      await rm(directory, { recursive: true, force: true });
    }
  }, 30_000);

  // HS2-R1KHPN: the poll ends without closing the shared watcher (closing one blocks
  // the event loop on macOS); a later error closes it and must not revive the poll.
  it('keeps the shared watcher after a long poll ends and ignores late watcher errors', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-watch-close-'));
    const locks = memoryLocks();
    const watcher = Object.assign(new EventEmitter(), { close: vi.fn() });
    const watchDirectory = vi.fn<WatchDirectory>(() => watcher);
    const a = new MigrationJobs(directory, async () => new Promise<undefined>(() => {}), undefined, locks.lock);
    const b = new MigrationJobs(directory, vi.fn(), undefined, locks.lock, undefined, watchDirectory);
    try {
      const current = await a.start(owner);
      for (let poll = 0; poll < 3; poll++) {
        const abort = new AbortController(),
          waiting = b.watch(owner.root, current.revision, abort.signal, 60_000);
        while (watchDirectory.mock.calls.length === 0) await new Promise((done) => setImmediate(done));
        abort.abort();
        expect((await waiting)?.revision).toBe(current.revision);
      }
      expect(watchDirectory).toHaveBeenCalledTimes(1);
      expect(watcher.close).not.toHaveBeenCalled();
      // A late error after the polls ended closes the watcher and must not start
      // re-reading a finished poll.
      watcher.emit('error', new Error('EMFILE: too many open files, watch'));
      expect(watcher.close).toHaveBeenCalledTimes(1);
      const idle = await b.watch(owner.root, current.revision, undefined, 1);
      expect(idle?.status).toBe('running');
      expect(watchDirectory).toHaveBeenCalledTimes(2);
      b.close();
      expect(watcher.close).toHaveBeenCalledTimes(2);
    } finally {
      await a.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  // HS2-D6TDWY: an owner persists its terminal checkpoint before releasing the
  // native locks. A foreign start in that window must rejoin, not misreport ownership.
  it('rejoins a finished foreign job while its owner is still releasing the native locks', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-release-window-'));
    const locks = memoryLocks();
    let openGate = () => {};
    const gate = new Promise<void>((done) => {
      openGate = done;
    });
    // HS2-PA1X6E: wait on each real signal (a durable terminal rename, a completed lock
    // release) rather than re-reading checkpoints in a loop. On a saturated CI disk every
    // re-read costs seconds of the 5 s budget.
    const releases: Promise<void>[] = [];
    const slowRelease = async (paths: string[]) => {
      const release = await locks.lock(paths);
      let released = () => {};
      releases.push(
        new Promise<void>((done) => {
          released = done;
        }),
      );
      return async () => {
        await gate;
        await release();
        released();
      };
    };
    // Finishing ends every run so far, so cleanup never waits on a run an assertion skipped.
    const runs: (() => void)[] = [];
    const finish = () => {
      runs.forEach((done) => {
        done();
      });
    };
    const runner = vi.fn(
      async () =>
        new Promise<undefined>((done) => {
          runs.push(() => {
            done(undefined);
          });
        }),
    );
    // Saves are serialized, so the status recorded before a save names the rename that follows.
    let saving: MigrationJob['status'] | undefined,
      terminalDurable = () => {};
    const durableTerminal = new Promise<void>((done) => {
      terminalDurable = done;
    });
    const a = new MigrationJobs(
      directory,
      runner,
      undefined,
      slowRelease,
      async (job) => {
        saving = job.status;
      },
      undefined,
      async (temporary, destination) => {
        await rename(temporary, destination);
        if (saving !== 'running') terminalDurable();
      },
    );
    const b = new MigrationJobs(directory, runner, undefined, slowRelease);
    try {
      const running = await a.start(owner);
      // A running foreign owner still holds the project exclusively.
      await expect(b.start(owner)).rejects.toThrow(/Another project/);
      finish();
      await durableTerminal;
      const durable = await b.snapshot(owner.root);
      expect(durable?.status).toBe('succeeded');
      // Inside the release window: same inputs rejoin the finished attempt...
      const rejoined = await b.start(owner);
      expect(rejoined.status).toBe('succeeded');
      expect(rejoined.attempt).toBe(running.attempt);
      expect((await b.start(owner)).revision).toBe(rejoined.revision);
      // ...while launching work still requires the locks and fails explicitly.
      await expect(b.start(owner, running.attempt)).rejects.toThrow(/Another project/);
      await expect(b.start({ ...owner, store: '/other.hs2' })).rejects.toThrow(/Another project/);
      expect(runner).toHaveBeenCalledTimes(1);
      expect(releases).toHaveLength(1);
      openGate();
      await releases[0];
      const retried = await b.start(owner, running.attempt);
      expect(retried.attempt).not.toBe(running.attempt);
      expect(runner).toHaveBeenCalledTimes(2);
    } finally {
      openGate();
      finish();
      // Releasing its locks is the last step of every run, after its terminal checkpoint.
      await Promise.all(releases);
      await a.flush();
      await b.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('never publishes success before the terminal checkpoint is durable', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-persist-'));
    const locks = memoryLocks();
    const jobs = new MigrationJobs(
      directory,
      async () => undefined,
      undefined,
      locks.lock,
      async (job) => {
        if (job.status === 'succeeded') throw new Error('Disk full saving result');
      },
    );
    try {
      const started = await jobs.start(owner);
      let terminal = await jobs.watch(owner.root, started.revision);
      while (terminal?.status === 'running') terminal = await jobs.watch(owner.root, terminal.revision);
      expect(terminal?.status).toBe('failed');
      expect(terminal?.error).toContain('Could not persist migration result');
      const durable = JSON.parse(await readFile(resolve(directory, `${started.id}.json`), 'utf8')) as MigrationJob;
      expect(durable.status).toBe('failed');
    } finally {
      await jobs.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('blocks another project sharing a store while an interrupted foreign owner is alive', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-foreign-orphan-'));
    const locks = memoryLocks();
    const initial = new MigrationJobs(directory, async () => undefined, undefined, locks.lock);
    try {
      const started = await initial.start(owner);
      await initial.flush();
      // Conservatively handle an interrupted checkpoint even if its owner PID was reused.
      await writeFile(
        resolve(directory, `${started.id}.json`),
        JSON.stringify({ ...started, status: 'interrupted', ownerPid: 987654 }),
      );
      const runner = vi.fn(async () => undefined);
      const restarted = new MigrationJobs(directory, runner, (pid) => pid === 987654, locks.lock);
      await expect(restarted.start({ ...owner, root: '/work/another', projectId: 'another' })).rejects.toThrow(
        /Another project/,
      );
      expect(runner).not.toHaveBeenCalled();
    } finally {
      await initial.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('refuses retry while an interrupted owner still has a live child', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-orphan-'));
    const locks = memoryLocks();
    let checkpointed = () => {};
    const saved = new Promise<void>((done) => {
      checkpointed = done;
    });
    const original = new MigrationJobs(
      directory,
      async (_job, progress) => {
        await progress({ version: 1, phase: 'process_owner', childPid: 987654 });
        checkpointed();
        return new Promise(() => {});
      },
      undefined,
      locks.lock,
    );
    try {
      const started = await original.start(owner);
      await saved;
      locks.crash();
      const restarted = new MigrationJobs(
        directory,
        async () => undefined,
        (pid) => pid === 987654,
        locks.lock,
      );
      expect((await restarted.snapshot(owner.root))?.status).toBe('interrupted');
      await expect(restarted.start(owner, started.attempt)).rejects.toThrow(
        /previous migration process is still running/,
      );
    } finally {
      await original.flush();
      await rm(directory, { recursive: true, force: true });
    }
  });
});

describe('migration stream protocol', () => {
  it('decodes split UTF-8 and CRLF records without inventing unknown denominators', () => {
    const lines: string[] = [],
      decoder = lineDecoder((line) => lines.push(line)),
      bytes = Buffer.from('é\r\nnext\rthird');
    decoder.push(bytes.subarray(0, 1));
    decoder.push(bytes.subarray(1, 4));
    decoder.push(bytes.subarray(4));
    decoder.end();
    expect(lines).toEqual(['é', 'next', 'third']);
    expect(() => {
      lineDecoder(() => {}).push(Buffer.from(`${'x'.repeat(1024 * 1024 + 1)}\n`));
    }).toThrow(/exceeds 1 MB/);
    expect(parseGitProgress('Compressing objects: 50% (2/4)')).toMatchObject({
      phase: 'compress_objects',
      completed: 2,
      total: 4,
    });
    expect(parseGitProgress('Enumerating objects: 8, done.')).toEqual({ version: 1, phase: 'enumerate_objects' });
    expect(parseGitProgress('remote: accepted')).toBeUndefined();
    expect(migrationCounter({ version: 1, phase: 'write_objects', transferredBytes: 1536 })).toBe('1.5 KB sent');
    expect(parseGitProgress('Writing objects: 50% (2/4), 1.25 MiB | 512.00 KiB/s')).toMatchObject({
      completed: 2,
      total: 4,
      transferredBytes: 1310720,
      bytesPerSecond: 524288,
    });
    expect(parseGitProgress('Writing objects: 2, 5 bytes')).toEqual({
      version: 1,
      phase: 'write_objects',
      transferredBytes: 5,
    });
    expect(parseMigrationProgress('{"version":1,"phase":"empty","completed":0,"total":0}').total).toBe(0);
    expect(() => parseMigrationProgress('{"version":2,"phase":"copy"}')).toThrow(/Unsupported/);
    expect(() => parseMigrationProgress('{"version":1,"phase":"copy","completed":-1}')).toThrow(/Unsupported/);
  });
});

it('keeps an idle revision watch pending until its bounded timeout', async () => {
  const directory = await mkdtemp(resolve(tmpdir(), 'migration-idle-'));
  const locks = memoryLocks();
  let finish = () => {};
  const jobs = new MigrationJobs(
    directory,
    async () =>
      new Promise<undefined>((done) => {
        finish = () => {
          done(undefined);
        };
      }),
    undefined,
    locks.lock,
  );
  try {
    const job = await jobs.start(owner),
      started = Date.now();
    expect((await jobs.watch(owner.root, job.revision, undefined, 60))?.revision).toBe(job.revision);
    expect(Date.now() - started).toBeGreaterThanOrEqual(50);
    finish();
    let terminal = await jobs.watch(owner.root, job.revision);
    while (terminal?.status === 'running') terminal = await jobs.watch(owner.root, terminal.revision);
    expect(terminal?.status).toBe('succeeded');
  } finally {
    finish();
    await jobs.flush();
    await rm(directory, { recursive: true, force: true });
  }
});
