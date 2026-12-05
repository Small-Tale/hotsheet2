import { createHash, randomUUID } from 'node:crypto';
import { watch as watchFiles } from 'node:fs';
import { mkdir, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { isRecord, parseJson } from './json-value';
import { acquireMigrationLock, type MigrationLock } from './migration-lock';
import type { MigrationJob, MigrationProgress, MigrationResult } from './migration-progress';
import { SharedDirectoryWatch, type WatchDirectory } from './shared-directory-watch';

export type MigrationOwner = Pick<MigrationJob, 'projectId' | 'root' | 'sourceIdentity' | 'store' | 'kind' | 'remote'>;
export type { DirectoryWatcher, WatchDirectory } from './shared-directory-watch';
/**
 * Non-persistent: a shared watcher lingering between long polls (HS2-R1KHPN) must never
 * keep a CLI or test process alive; an open long poll keeps its own idle timer.
 */
export const nativeWatchDirectory: WatchDirectory = (directory, changed) =>
  watchFiles(directory, { persistent: false }, (_event, filename) => {
    changed(filename);
  });
/**
 * Re-read interval for a foreign checkpoint, used only while the OS cannot start a
 * native directory watcher. It reads local checkpoint files, never the network.
 */
export const CHECKPOINT_REREAD_INTERVAL_MS = 250;
export type MigrationJobRunner = (
  job: MigrationJob,
  progress: (event: MigrationProgress) => void | Promise<void>,
) => Promise<MigrationResult | undefined>;

/** One durable owner per canonical project/store. Request cancellation only removes a watcher. */
export class MigrationJobs {
  private jobs = new Map<string, MigrationJob>();
  private listeners = new Map<string, Set<() => void>>();
  private writes = Promise.resolve();
  private starts = Promise.resolve();
  private active = new Set<string>();
  private loaded = false;
  private loading?: Promise<void>;
  /** One native watcher for every foreign long poll on this registry (HS2-R1KHPN). */
  private sharedWatch?: SharedDirectoryWatch;
  constructor(
    private directory: string,
    private runner: MigrationJobRunner,
    private alive = (pid: number) => {
      try {
        process.kill(pid, 0);
        return true;
      } catch {
        return false;
      }
    },
    private lock: MigrationLock = acquireMigrationLock,
    private beforeSave: (job: MigrationJob) => Promise<void> = async () => {},
    private watchDirectory: WatchDirectory = nativeWatchDirectory,
    private replaceCheckpoint: typeof rename = rename,
  ) {}

  private async load() {
    if (this.loaded) return;
    await (this.loading ??= this.loadFiles());
  }
  private async loadFiles() {
    await mkdir(this.directory, { recursive: true });
    for (const name of await readdir(this.directory)) {
      if (!/^[a-f0-9]{64}\.json$/.test(name)) continue;
      const value = parseJson(await readFile(resolve(this.directory, name), 'utf8'));
      if (
        !isRecord(value) ||
        typeof value.id !== 'string' ||
        !value.id ||
        typeof value.attempt !== 'string' ||
        !value.attempt ||
        typeof value.root !== 'string' ||
        !value.root ||
        !Number.isSafeInteger(value.revision)
      )
        throw new Error('Invalid migration job checkpoint. Keep the checkpoint for recovery.');
      const job = value as unknown as MigrationJob;
      if (job.status === 'running' && !this.alive(job.ownerPid)) {
        job.status = 'interrupted';
        job.error =
          'The migration owner changed before completion. Retry after its previous processes have ended to resume verified import work.';
        job.revision++;
        job.updatedAt = new Date().toISOString();
      }
      const known = this.jobs.get(job.id);
      if (!this.active.has(job.id) && (!known || job.revision >= known.revision)) this.jobs.set(job.id, job);
    }
    this.loaded = true;
  }
  private copy(job: MigrationJob): MigrationJob {
    return structuredClone(job);
  }
  private save(job: MigrationJob): Promise<void> {
    const snapshot = this.copy(job);
    const writing = this.writes
      .catch(() => {})
      .then(async () => {
        await this.beforeSave(snapshot);
        const path = resolve(this.directory, `${snapshot.id}.json`),
          temporary = `${path}.${randomUUID()}.tmp`;
        try {
          await writeFile(temporary, `${JSON.stringify(snapshot)}\n`, { flag: 'wx' });
          // Windows can deny replacement while a foreign snapshot reader briefly
          // holds the old checkpoint open. Keep the new file intact and retry the
          // atomic replacement; removing the destination would lose recovery data.
          for (let attempt = 0; ; attempt++) {
            try {
              await this.replaceCheckpoint(temporary, path);
              break;
            } catch (error) {
              const code = (error as NodeJS.ErrnoException).code;
              if (attempt === 7 || (code !== 'EPERM' && code !== 'EACCES' && code !== 'EBUSY')) throw error;
              await new Promise((done) => setTimeout(done, Math.min(10 * 2 ** attempt, 160)));
            }
          }
        } finally {
          await rm(temporary, { force: true });
        }
      });
    this.writes = writing;
    return writing;
  }
  private changed(job: MigrationJob) {
    job.revision++;
    job.updatedAt = new Date().toISOString();
    for (const listener of this.listeners.get(job.id) ?? []) listener();
  }
  async snapshot(root: string): Promise<MigrationJob | undefined> {
    await this.load();
    const id = createHash('sha256').update(root).digest('hex');
    if (!this.active.has(id)) await this.loadFiles();
    const job = [...this.jobs.values()].find((value) => value.root === root);
    return job ? this.copy(job) : undefined;
  }
  async start(owner: MigrationOwner, retryAttempt?: string): Promise<MigrationJob> {
    let snapshot: MigrationJob | undefined;
    const starting = this.starts
      .catch(() => {})
      .then(async () => {
        await this.load();
        const id = createHash('sha256').update(owner.root).digest('hex');
        const matches = (value: MigrationJob) =>
          value.kind === owner.kind &&
          value.store === owner.store &&
          value.remote === owner.remote &&
          value.sourceIdentity === owner.sourceIdentity;
        const current = this.jobs.get(id);
        if (current?.status === 'running' && this.active.has(id)) {
          if (!matches(current)) throw new Error('This project already has migration or backup work in progress.');
          snapshot = this.copy(current);
          return;
        }
        const storeId = createHash('sha256').update(owner.store).digest('hex');
        const rejoinsFinished = (value: MigrationJob) =>
          (value.status === 'succeeded' || value.status === 'failed') &&
          !retryAttempt &&
          (matches(value) ||
            (value.kind === 'backup' &&
              owner.kind === 'import' &&
              value.store === owner.store &&
              value.sourceIdentity === owner.sourceIdentity));
        let release: () => Promise<void>;
        try {
          release = await this.lock([
            resolve(this.directory, 'locks', `project-${id}`),
            resolve(this.directory, 'locks', `store-${storeId}`),
          ]);
        } catch (error) {
          // An owner makes its terminal checkpoint durable before it releases the
          // native locks. A start racing that release must rejoin the finished job,
          // exactly as it would under the lock, not report foreign ownership.
          await this.loadFiles();
          const settled = this.jobs.get(id);
          if (settled && rejoinsFinished(settled)) {
            snapshot = this.copy(settled);
            return;
          }
          throw error;
        }
        let transferred = false;
        try {
          // Refresh under the native locks: another bridge may have completed work
          // since this instance first read its registry.
          await this.loadFiles();
          const previous = this.jobs.get(id),
            same = previous && matches(previous);
          if (
            previous?.status === 'interrupted' &&
            ((previous.ownerPid !== process.pid && this.alive(previous.ownerPid)) ||
              (previous.childPid && this.alive(previous.childPid)))
          )
            throw new Error(
              'The previous migration process is still running. Reconnect after it ends before retrying.',
            );
          if (previous?.status === 'running') {
            if (!same) throw new Error('This project already has migration or backup work in progress.');
            snapshot = this.copy(previous);
            return;
          }
          if (
            previous?.kind === 'backup' &&
            owner.kind === 'import' &&
            previous.store === owner.store &&
            previous.sourceIdentity === owner.sourceIdentity &&
            !retryAttempt
          ) {
            snapshot = this.copy(previous);
            return;
          }
          if (retryAttempt && !same)
            throw new Error('Retry inputs changed. Reopen the owning project before starting a different operation.');
          if (same && !retryAttempt) {
            snapshot = this.copy(previous);
            return;
          }
          if (retryAttempt && previous?.attempt !== retryAttempt)
            throw new Error('This retry belongs to an older migration attempt. Reopen its current status.');
          if (
            [...this.jobs.values()].some(
              (job) =>
                (job.status === 'running' ||
                  (job.status === 'interrupted' && job.ownerPid !== process.pid && this.alive(job.ownerPid)) ||
                  (job.childPid && this.alive(job.childPid))) &&
                job.store === owner.store,
            )
          )
            throw new Error('Another project is already importing or backing up this ticket repository.');
          const job: MigrationJob = {
            ...owner,
            id,
            attempt: randomUUID(),
            revision: (previous?.revision ?? 0) + 1,
            status: 'running',
            progress: { version: 1, phase: owner.kind === 'import' ? 'starting' : 'push_start' },
            warnings: [],
            actionableWarnings: [],
            ownerPid: process.pid,
            updatedAt: new Date().toISOString(),
          };
          await this.save(job);
          this.jobs.set(id, job);
          this.active.add(id);
          snapshot = this.copy(job);
          transferred = true;
          void this.execute(job, release);
        } finally {
          if (!transferred) await release();
        }
      });
    this.starts = starting;
    await starting;
    return snapshot!;
  }
  private async execute(job: MigrationJob, release: () => Promise<void>) {
    let lastProgress = 0;
    const terminal = this.copy(job);
    try {
      terminal.result = await this.runner(this.copy(job), (event) => {
        if (event.childPid !== undefined) {
          job.childPid = event.childPid || undefined;
          job.revision++;
          return this.save(job).then(() => {
            for (const listener of this.listeners.get(job.id) ?? []) listener();
          });
        }
        if (event.warning && !job.warnings.includes(event.warning))
          job.warnings = [...job.warnings.slice(-19), event.warning];
        if (event.warning && event.warningActionable && !job.actionableWarnings?.includes(event.warning))
          job.actionableWarnings = [...(job.actionableWarnings ?? []).slice(-19), event.warning];
        if (
          !event.warning &&
          event.phase === job.progress.phase &&
          event.completed !== event.total &&
          Date.now() - lastProgress < 100
        )
          return;
        lastProgress = Date.now();
        job.progress = event;
        this.changed(job);
        void this.save(job).catch(() => {});
      });
      await this.writes;
      terminal.status = 'succeeded';
      terminal.progress = { version: 1, phase: 'complete' };
    } catch (error) {
      terminal.status = 'failed';
      terminal.progress = job.progress;
      terminal.error = error instanceof Error ? error.message : String(error);
    }
    terminal.childPid = job.childPid;
    terminal.warnings = job.warnings;
    terminal.actionableWarnings = job.actionableWarnings;
    terminal.revision = job.revision + 1;
    terminal.updatedAt = new Date().toISOString();
    try {
      await this.save(terminal);
    } catch (error) {
      terminal.status = 'failed';
      terminal.error = `Could not persist migration result: ${error instanceof Error ? error.message : String(error)}`;
      terminal.revision++;
      await this.save(terminal).catch(() => {});
    }
    await release();
    this.active.delete(job.id);
    this.jobs.set(job.id, terminal);
    for (const listener of this.listeners.get(job.id) ?? []) listener();
  }
  /**
   * Observe a foreign owner's checkpoint through the registry's shared directory
   * watcher (HS2-R1KHPN), which also asks for catch-up reads until its stream is
   * proven live. A native directory watcher can fail to start under OS resource
   * pressure (macOS FSEvents reports EMFILE, Linux inotify ENOSPC), synchronously or
   * later through `error`. That must not fail the long poll, so the subscription
   * degrades to re-reading the checkpoint revision until the poll ends. Comparing
   * revisions (not file stats) leaves no gap to miss a change made while switching.
   */
  private watchCheckpoint(id: string, changed: () => void, recheck: () => Promise<void>): () => void {
    let closed = false,
      reading = false,
      fallback: ReturnType<typeof setInterval> | undefined;
    const reread = () => {
      if (reading || closed) return;
      reading = true;
      void recheck().finally(() => {
        reading = false;
      });
    };
    this.sharedWatch ??= new SharedDirectoryWatch({
      directory: this.directory,
      watchDirectory: this.watchDirectory,
      writeProbe: (name) => writeFile(resolve(this.directory, name), ''),
      removeProbe: (name) => rm(resolve(this.directory, name), { force: true }),
    });
    const unsubscribe = this.sharedWatch.subscribe(`${id}.json`, {
      changed,
      recheck: reread,
      failed: () => {
        if (closed || fallback) return;
        fallback = setInterval(reread, CHECKPOINT_REREAD_INTERVAL_MS);
        // Events may have been lost before the failure surfaced.
        reread();
      },
    });
    return () => {
      closed = true;
      unsubscribe();
      clearInterval(fallback);
    };
  }
  /** Whether the shared foreign watcher has proven its stream live (diagnostics and tests). */
  get foreignWatchLive(): boolean {
    return this.sharedWatch?.live ?? false;
  }
  /** Close the shared directory watcher (shutdown and tests); a later poll reopens it. */
  close(): void {
    this.sharedWatch?.close();
  }
  /** Flush checkpoints before a graceful shutdown or a persistence assertion. */
  async flush(): Promise<void> {
    await this.writes;
  }
  async watch(root: string, after: number, signal?: AbortSignal, idleMs = 25_000): Promise<MigrationJob | undefined> {
    const initial = await this.snapshot(root);
    if (!initial || initial.revision > after || initial.status !== 'running') return initial;
    await new Promise<void>((resolveWatch, rejectWatch) => {
      const listeners = this.listeners.get(initial.id) ?? new Set<() => void>();
      this.listeners.set(initial.id, listeners);
      // Watcher callbacks and errors are asynchronous, so `finish` can only run
      // after the subscription below has been recorded.
      const subscription = { done: false, close: () => {} };
      const finish = () => {
        if (subscription.done) return;
        subscription.done = true;
        subscription.close();
        clearTimeout(timeout);
        signal?.removeEventListener('abort', finish);
        listeners.delete(finish);
        resolveWatch();
      };
      // A foreign owner may have renamed its checkpoint before a watcher was
      // observing it. Re-read after (re)subscribing to close that gap.
      const recheck = () =>
        this.snapshot(root)
          .then((latest) => {
            if (!latest || latest.revision !== initial.revision || latest.status !== 'running') finish();
          })
          .catch((error: unknown) => {
            finish();
            rejectWatch(error instanceof Error ? error : new Error(String(error)));
          });
      const timeout = setTimeout(finish, idleMs);
      listeners.add(finish);
      signal?.addEventListener('abort', finish, { once: true });
      if (signal?.aborted || this.jobs.get(initial.id)?.revision !== initial.revision) {
        finish();
        return;
      }
      if (this.active.has(initial.id)) return;
      subscription.close = this.watchCheckpoint(initial.id, finish, recheck);
      void recheck();
    });
    return this.snapshot(root);
  }
}
