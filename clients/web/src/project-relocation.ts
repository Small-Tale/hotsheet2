/**
 * HS2-86ES0B: a remembered project root that `hotsheet-cli checkout relocate` moved resolves to
 * the checkout's current root instead of failing with ENOENT. The server's checkout registry owns
 * the evidence (`POST /projects/follow-relocation`); nothing here searches the disk, so a folder
 * moved without telling the registry still fails and its tab keeps the Retry and Close actions.
 */

export interface RelocationLookup {
  /** Canonicalize an existing path; rejects with an `ENOENT` error for a vanished one. */
  realpath: (path: string) => Promise<string>;
  /** The current root of the checkout an explicit relocate moved away from `root`, if any. */
  followRelocation: (root: string) => Promise<string | undefined>;
}

/** Errors that mean the remembered folder is gone, not that it is unreadable. */
export function isMissingPathError(error: unknown): boolean {
  const code = (error as { code?: unknown } | null)?.code;
  return code === 'ENOENT' || code === 'ENOTDIR';
}

/**
 * The canonical root to open for a remembered `root`: the folder itself when it exists, else the
 * current root of the checkout relocated away from it. Any other failure, or a vanished root the
 * registry cannot follow, rethrows the original error so the restore failure still names it.
 */
export async function resolveProjectRoot(root: string, lookup: RelocationLookup): Promise<string> {
  try {
    return await lookup.realpath(root);
  } catch (error) {
    if (!isMissingPathError(error)) throw error;
    const moved = await lookup.followRelocation(root).catch(() => undefined);
    if (!moved) throw error;
    return lookup.realpath(moved);
  }
}

/**
 * HS2-YEGZCE: a remembered project path that is now a file must not open as a project. POSIX
 * reports that by itself: reading `<file>/.hotsheet2/store` fails with ENOTDIR. Windows reports a
 * path through a file as ENOENT, which reads as "no store link", so the file opened as a project.
 * Checking the resolved root up front gives every platform the same ENOTDIR, named with the root
 * as remembered so the restore failure compares it with the tab's own root (a Windows temporary
 * folder may be remembered by its 8.3 short name while `realpath` returns the long one).
 */
export async function requireProjectFolder(
  resolved: string,
  remembered: string,
  isDirectory: (path: string) => Promise<boolean>,
): Promise<string> {
  if (await isDirectory(resolved)) return resolved;
  throw Object.assign(new Error(`ENOTDIR: not a directory, open '${remembered}'`), {
    code: 'ENOTDIR',
    syscall: 'open',
    path: remembered,
  });
}
