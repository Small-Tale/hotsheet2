import { readdir, rm } from 'node:fs/promises';
import { join, relative } from 'node:path';

/**
 * HS2-ZPG6YY: remove a spec's temporary fixture tree, naming what was left when Windows refuses.
 *
 * On Windows a file that another process still holds open with delete sharing (as Rust's
 * `std::fs::File` opens it) is only marked for deletion; the entry stays until the last handle
 * closes, so removing its parent fails with ENOTEMPTY. A sharing violation on the directory itself
 * (a process's working directory, HS2-Q7YWC2) fails with EBUSY or EPERM. Each refusal waits and
 * tries again within a fixed bound, and each one is recorded with the entries still present. A
 * handle that outlives the bound is a leak: the removal fails with those entries instead of being
 * hidden behind more retries.
 */

/** The Windows refusals a closing handle can cause; anything else fails at once. */
export const RETRYABLE_REMOVAL_CODES: readonly string[] = ['ENOTEMPTY', 'EBUSY', 'EPERM'];

const MAX_LISTED = 20;

export interface FixtureRemovalOptions {
  /** Removal attempts in all, including the first. */
  attempts?: number;
  /** Wait before the second attempt; it doubles after each refusal. */
  firstDelayMs?: number;
  /** Called with a description of each refused attempt that will be retried. */
  onRetry?: (description: string) => void;
  remove?: (path: string) => Promise<void>;
  list?: (path: string) => Promise<string[]>;
  sleep?: (ms: number) => Promise<void>;
}

/** Every entry under `root`, as paths relative to it, at most `MAX_LISTED` of them. */
export async function remainingEntries(root: string): Promise<string[]> {
  const entries: string[] = [];
  const visit = async (directory: string) => {
    let children;
    try {
      children = await readdir(directory, { withFileTypes: true });
    } catch {
      return;
    }
    for (const child of children) {
      if (entries.length >= MAX_LISTED) return;
      const path = join(directory, child.name);
      entries.push(relative(root, path).replaceAll('\\', '/') + (child.isDirectory() ? '/' : ''));
      if (child.isDirectory()) await visit(path);
    }
  };
  await visit(root);
  return entries;
}

function errorCode(error: unknown): string | undefined {
  return typeof error === 'object' && error !== null && 'code' in error && typeof error.code === 'string'
    ? error.code
    : undefined;
}

/**
 * Remove `root` recursively. A retryable refusal waits 100, 200, 400… ms (about 6 s in all by
 * default) and tries again; the last refusal throws with the entries that remained.
 */
export async function removeFixtureTree(root: string, options: FixtureRemovalOptions = {}): Promise<void> {
  const {
    attempts = 7,
    firstDelayMs = 100,
    onRetry,
    remove = (path) => rm(path, { recursive: true, force: true }),
    list = remainingEntries,
    sleep = (ms) =>
      new Promise((resolve) => {
        setTimeout(resolve, ms);
      }),
  } = options;
  let delay = firstDelayMs;
  for (let attempt = 1; ; attempt++) {
    try {
      await remove(root);
      return;
    } catch (error) {
      const code = errorCode(error);
      if (!code || !RETRYABLE_REMOVAL_CODES.includes(code)) throw error;
      const left = await list(root);
      const description = `${code} on attempt ${attempt} of ${attempts}; remaining: ${left.length ? left.join(', ') : 'none'}`;
      if (attempt >= attempts) throw new Error(`Fixture removal failed (HS2-ZPG6YY): ${description}`, { cause: error });
      onRetry?.(description);
      await sleep(delay);
      delay *= 2;
    }
  }
}
