import { spawnSync } from 'node:child_process';

import { provenChild, windowsFiletime, windowsProcessTable } from './windows-process-table.mjs';

// The server was created before `trackServerProcess` ran, at most this long before on a loaded
// runner. Its children are younger still.
const SPAWN_SLACK_MS = 5_000;
// `spawn` returns after CreateProcess, so the server is not younger than the tracking call; this
// covers the coarser tick of the system clock behind `Date.now`.
const CLOCK_SLACK_MS = 100;

/**
 * Observe the owned server before it can exit (HS2-0BQ8J9/HS2-XP3Y4D). `spawnedAfter` and
 * `trackedAt` bracket its creation FILETIME, so its children can be proven after it has exited and
 * a later process reusing its pid is not taken for it (HS2-2XEDBD).
 */
export function trackServerProcess(child, { drained, now = Date.now } = {}) {
  const exited = new Promise((resolveExit) => child.once('exit', (code) => resolveExit(code)));
  const closed = new Promise((resolveClose) => child.once('close', (code) => resolveClose(code)));
  const trackedAt = now();
  return {
    child,
    exited,
    closed,
    drained,
    spawnedAfter: windowsFiletime(trackedAt - SPAWN_SLACK_MS),
    trackedAt: windowsFiletime(trackedAt + CLOCK_SLACK_MS),
  };
}

/**
 * Query only the processes that are provably children of the server this fixture launched, never by
 * process name or port. A ppid alone is not proof on Windows: an orphan keeps its exited creator's
 * pid, which Windows reuses, so every link is checked against creation times (HS2-2XEDBD). The
 * shared process-table helper answers without a PowerShell cold start per call (HS2-S5BQRD).
 */
export async function windowsDescendants(server, table = windowsProcessTable(), platform = process.platform) {
  if (platform !== 'win32') return [];
  const pid = server?.child?.pid;
  if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error('Missing owned Windows server PID.');
  let rows;
  try {
    rows = await table.snapshot();
  } catch (error) {
    throw new Error(`Could not inspect owned Windows descendants (${error.message}).`, { cause: error });
  }
  // A live row with this pid is the server only if it was created between the spawn bound and the
  // tracking call. Otherwise the server has exited: the spawn bound stands in for its creation
  // time, and a later process reusing the pid was created after every real orphan of the server.
  const root = rows.get(pid);
  // The helper reports 0 for a process it may not open: then the row proves nothing either way.
  const rootTime = root && /^[1-9]\d*$/u.test(root.started) ? BigInt(root.started) : undefined;
  const live =
    rootTime !== undefined && rootTime >= BigInt(server.spawnedAfter) && rootTime <= BigInt(server.trackedAt);
  const reusedAt = root && !live ? rootTime : undefined;
  return [...rows.values()]
    .filter(
      (row) =>
        row.ppid === pid &&
        provenChild(row, live ? root.started : server.spawnedAfter) &&
        (reusedAt === undefined || BigInt(row.started) < reusedAt),
    )
    .map((row) => ({ ProcessId: row.pid, Name: row.name }));
}

async function waitForWindowsDescendants(server) {
  const deadline = Date.now() + 10_000;
  for (;;) {
    const remaining = await windowsDescendants(server);
    if (remaining.length === 0) return;
    if (Date.now() >= deadline) {
      throw new Error(
        `Owned Windows server ${server.child.pid} retained ${remaining.length} descendants after shutdown.`,
      );
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

/** Stop only this test's server, then wait for inherited pipes or an explicit descendant drain. */
export async function stopServerProcess(server) {
  const { child, closed, drained } = server;
  // HS2-0BQ8J9: esbuild inherits Vite's stderr. Parent exit does not mean its native service
  // has closed that pipe or finished writing. Windows may close inherited pipes before a
  // descendant exits, so callers with an explicit lifetime signal pass `drained` too.
  // The taken-port child may already have exited.
  if (child.exitCode !== null || child.signalCode !== null) {
    await closed;
    if (drained) await drained;
    else await waitForWindowsDescendants(server);
    return;
  }
  if (process.platform === 'win32' && !drained) {
    // Taskkill follows this still-live owned parent and its esbuild service before Node can
    // reap the parent PID. A post-close query below also covers descendants on an exit race.
    spawnSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true });
  } else {
    child.kill('SIGTERM');
  }
  const force = setTimeout(() => child.kill('SIGKILL'), 10_000);
  try {
    await closed;
    if (drained) await drained;
    else await waitForWindowsDescendants(server);
  } finally {
    clearTimeout(force);
  }
}
