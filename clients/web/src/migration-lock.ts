import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { cargoDebugBinary } from '../scripts/cargo-debug-binary.mjs';
import { spawn } from './child-process';
import { nonBlank } from './machine-home';
import { developmentRepositoryRoot } from './repository-root';

export type MigrationLock = (paths: string[]) => Promise<() => Promise<void>>;

/**
 * The migrator that holds a migration job's native lock. An explicit `HOTSHEET_MIGRATE_BIN` wins
 * (the production host pins its snapshot copy); otherwise it is the checkout's Cargo debug build. The
 * checkout comes from `HOTSHEET_REPO_ROOT` or the working directory, never from this module's own
 * location: the stable dev host serves a snapshot under the user cache directory, where a
 * module-relative path resolved to `…/Library/Caches/target/debug/hotsheet-migrate` and every HS1
 * import failed with a spawn ENOENT (HS2-KFKE8W). A blank override counts as unset (HS2-GVSJ5Y).
 */
export function migrationLockBinary(
  environment: Readonly<Record<string, string | undefined>> = process.env,
  cwd = process.cwd(),
  platform = process.platform,
): string {
  return (
    nonBlank(environment.HOTSHEET_MIGRATE_BIN) ??
    cargoDebugBinary(developmentRepositoryRoot(cwd, environment), 'hotsheet-migrate', environment, platform)
  );
}

/**
 * Native advisory locks release on process exit; lock files are never unlinked.
 *
 * The helper runs in the OS temporary directory, not the bridge's own (HS2-TBD9H2). Under stable
 * dev the bridge's directory is the served `hotsheet-web-stable-*` snapshot, and the helper lives
 * as long as a running job. Stopping stable dev on Windows terminates Vite alone, and Windows
 * refuses to remove a directory a live process works in, so the snapshot's removal failed with
 * EBUSY. Its lock paths are absolute, and the binary is resolved against this process's directory
 * first, as the existence check already resolves it (HS2-31MEVY runs the server's sampler tools
 * outside its directory the same way).
 */
export const acquireMigrationLock: MigrationLock = (paths) =>
  new Promise((resolveLock, reject) => {
    const binary = resolve(migrationLockBinary());
    if (!existsSync(binary)) {
      reject(
        new Error(
          `Hot Sheet migrator is not built at ${binary}. Run cargo build -p hotsheet-cli --bin hotsheet-migrate.`,
        ),
      );
      return;
    }
    const child = spawn(binary, ['--hold-job-lock', ...paths.sort()], {
      cwd: tmpdir(),
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    let output = '',
      diagnostic = '',
      acquired = false;
    const closed = new Promise<void>((resolveClosed) =>
      child.once('close', () => {
        resolveClosed();
      }),
    );
    child.stderr.on('data', (chunk: Buffer) => {
      diagnostic = (diagnostic + chunk.toString()).slice(-4096);
    });
    child.stdout.on('data', (chunk: Buffer) => {
      output += chunk.toString();
      if (!acquired && output.includes('locked\n')) {
        acquired = true;
        resolveLock(async () => {
          child.stdin.end();
          await closed;
        });
      }
    });
    child.once('error', reject);
    child.once('close', () => {
      if (!acquired) reject(new Error(diagnostic.trim() || 'Another bridge owns this migration repository.'));
    });
  });
