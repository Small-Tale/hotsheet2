import { EventEmitter } from 'node:events';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { relative, resolve } from 'node:path';
import { PassThrough } from 'node:stream';

import { afterEach, describe, expect, it, vi } from 'vitest';

import { acquireMigrationLock, migrationLockBinary } from './migration-lock';

// The lock helper's spawn, observed at the one child-process boundary (HS2-TBD9H2).
const childProcess = vi.hoisted(() => ({ spawn: vi.fn() }));
vi.mock('./child-process', () => childProcess);

/** A helper child that reports the lock as held and exits once its stdin closes. */
function fakeLockHolder() {
  const child = Object.assign(new EventEmitter(), {
    stdin: new PassThrough(),
    stdout: new PassThrough(),
    stderr: new PassThrough(),
  });
  child.stdin.on('finish', () => child.emit('close', 0));
  queueMicrotask(() => child.stdout.write('locked\n'));
  return child;
}

describe('migrationLockBinary (HS2-KFKE8W)', () => {
  it('follows the checkout root instead of the running module location', () => {
    // The stable dev host serves a snapshot from the user cache directory and names the checkout.
    const snapshot = '/Users/someone/Library/Caches/hotsheet-web-stable/snapshot-abc';
    const debug = resolve(
      '/work/hotsheet2',
      'target/debug',
      `hotsheet-migrate${process.platform === 'win32' ? '.exe' : ''}`,
    );
    expect(migrationLockBinary({ HOTSHEET_REPO_ROOT: '/work/hotsheet2' }, snapshot)).toBe(debug);
    // A plain dev host runs from clients/web inside the checkout.
    expect(migrationLockBinary({}, '/work/hotsheet2/clients/web')).toBe(debug);
    // The production host pins its snapshot copy explicitly.
    expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: '/tmp/snapshot/bin/hotsheet-migrate' }, snapshot)).toBe(
      '/tmp/snapshot/bin/hotsheet-migrate',
    );
    expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: '', HOTSHEET_REPO_ROOT: '/work/hotsheet2' }, snapshot)).toBe(
      debug,
    );
  });

  it('selects the Windows executable and preserves an explicit pinned override (HS2-NRYAXT)', () => {
    const root = resolve('synthetic-repo');
    expect(migrationLockBinary({ HOTSHEET_REPO_ROOT: root }, root, 'win32')).toBe(
      resolve(root, 'target/debug/hotsheet-migrate.exe'),
    );
    expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: '/snapshot/migrate.exe' }, root, 'win32')).toBe(
      '/snapshot/migrate.exe',
    );
  });

  it('HS2-0XGJ5K resolves a relative Cargo target from the checkout under a stable snapshot', () => {
    const root = resolve('synthetic-repo');
    const environment = { HOTSHEET_REPO_ROOT: root, CARGO_TARGET_DIR: 'isolated build' };
    expect(migrationLockBinary(environment, '/tmp/snapshot', 'win32')).toBe(
      resolve(root, 'isolated build/debug/hotsheet-migrate.exe'),
    );
  });
});

describe('migrationLockBinary blank override (HS2-GVSJ5Y)', () => {
  const checkout = '/work/hotsheet2/clients/web';
  const debug = resolve(
    '/work/hotsheet2',
    'target/debug',
    `hotsheet-migrate${process.platform === 'win32' ? '.exe' : ''}`,
  );

  it('falls back to the checkout build for an unset, empty, or whitespace-only override', () => {
    for (const blank of [undefined, '', ' ', '\t\n ']) {
      expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: blank }, checkout)).toBe(debug);
      // A blank repository root is unset too, so the checkout comes from the working directory.
      expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: blank, HOTSHEET_REPO_ROOT: blank }, checkout)).toBe(debug);
    }
  });

  it('uses a relative or absolute override as given', () => {
    expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: 'bin/hotsheet-migrate' })).toBe('bin/hotsheet-migrate');
    expect(migrationLockBinary({ HOTSHEET_MIGRATE_BIN: '/pinned/hotsheet-migrate' })).toBe('/pinned/hotsheet-migrate');
  });
});

describe('acquireMigrationLock preflight (HS2-KFKE8W)', () => {
  const previous = process.env.HOTSHEET_MIGRATE_BIN;
  afterEach(() => {
    if (previous === undefined) delete process.env.HOTSHEET_MIGRATE_BIN;
    else process.env.HOTSHEET_MIGRATE_BIN = previous;
  });

  it('explains a missing migrator instead of surfacing a raw spawn error', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-lock-missing-'));
    try {
      const missing = resolve(directory, 'hotsheet-migrate');
      process.env.HOTSHEET_MIGRATE_BIN = missing;
      await expect(acquireMigrationLock([resolve(directory, 'a')])).rejects.toThrow(
        `Hot Sheet migrator is not built at ${missing}. Run cargo build -p hotsheet-cli --bin hotsheet-migrate.`,
      );
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});

describe('acquireMigrationLock working directory (HS2-TBD9H2)', () => {
  const previous = process.env.HOTSHEET_MIGRATE_BIN;
  afterEach(() => {
    if (previous === undefined) delete process.env.HOTSHEET_MIGRATE_BIN;
    else process.env.HOTSHEET_MIGRATE_BIN = previous;
    childProcess.spawn.mockReset();
  });

  it('runs the helper outside the serving directory, from the binary the preflight found', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'migration-lock-cwd-'));
    try {
      const binary = resolve(directory, 'hotsheet-migrate');
      await writeFile(binary, '');
      // A relative override names the file relative to this process, as the preflight checks it.
      process.env.HOTSHEET_MIGRATE_BIN = relative(process.cwd(), binary);
      childProcess.spawn.mockImplementation(fakeLockHolder);
      const lockPaths = [resolve(directory, 'locks/store-b'), resolve(directory, 'locks/project-a')];

      const release = await acquireMigrationLock(lockPaths);

      expect(childProcess.spawn).toHaveBeenCalledTimes(1);
      const [command, args, options] = childProcess.spawn.mock.calls[0] as [string, string[], { cwd?: string }];
      expect(command).toBe(binary);
      expect(args).toEqual(['--hold-job-lock', ...[...lockPaths].sort()]);
      // Not the bridge's directory, which under stable dev is the removable snapshot.
      expect(options.cwd).toBe(tmpdir());
      await release();
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});
