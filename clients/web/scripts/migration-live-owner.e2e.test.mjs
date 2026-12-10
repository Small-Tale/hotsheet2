import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readdir, readFile, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

// HS2-PDB7MZ: the migration live test (src/migration-server-integration.test.ts) launches a real
// hotsheet-server through the project bridge. A run killed before its `finally` (a timeout, Ctrl-C,
// a removed worktree) left that server running for hours under launchd, holding its deleted home.
// This kills a real run's whole process group once its server has registered, and requires the
// server to stop on its own. Opt-in with the live test it drives: HOTSHEET_LIVE_SERVER=1.
const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === 'EPERM';
  }
}

/** Re-check `ready` with a growing interval until it holds or `budgetMs` passes. */
async function until(ready, budgetMs) {
  for (let waited = 0, step = 25; waited < budgetMs; waited += step, step = Math.min(250, step * 2)) {
    const value = await ready();
    if (value) return value;
    await new Promise((resolveWait) => setTimeout(resolveWait, step));
  }
  return ready();
}

/** The pid of a server registered under a workspace in `parent`, once one has registered. */
async function registeredServer(parent) {
  for (const workspace of await readdir(parent).catch(() => [])) {
    const instances = resolve(parent, workspace, 'home', 'instances');
    for (const name of await readdir(instances).catch(() => [])) {
      if (!name.endsWith('.json')) continue;
      const text = await readFile(resolve(instances, name), 'utf8').catch(() => '');
      const pid = Number(text && JSON.parse(text).pid);
      if (Number.isInteger(pid) && pid > 0) return { pid, workspace: resolve(parent, workspace) };
    }
  }
  return undefined;
}

describe.skipIf(process.env.HOTSHEET_LIVE_SERVER !== '1' || process.platform === 'win32')(
  'migration live test ownership',
  () => {
    it('stops the server of a run killed before its cleanup', async () => {
      const parent = await realpath(await mkdtemp(resolve(tmpdir(), 'hs-migration-owner-')));
      // Its own process group, so one kill ends Vitest and its workers as Ctrl-C or a timeout would.
      const run = spawn(
        process.execPath,
        [
          resolve(webRoot, 'node_modules/vitest/vitest.mjs'),
          'run',
          '--project',
          'binaries',
          'src/migration-server-integration.test.ts',
          '--retry=0',
        ],
        {
          cwd: webRoot,
          detached: true,
          stdio: 'ignore',
          env: { ...process.env, HOTSHEET_VITEST_BUILD: 'skip', HOTSHEET_MIGRATION_LIVE_TMP: parent },
        },
      );
      const exited = once(run, 'exit');
      let server;
      try {
        server = await until(() => registeredServer(parent), 90_000);
        expect(server, 'the live run registers a server').toBeDefined();
        process.kill(-run.pid, 'SIGKILL');
        await exited;
        // The server checks its owner every 250 ms (HS2-BNGHKM), then shuts down.
        expect(await until(() => !alive(server.pid), 20_000), 'the orphaned server stops on its own').toBe(true);
      } finally {
        try {
          process.kill(-run.pid, 'SIGKILL');
        } catch {
          /* Already gone. */
        }
        if (server && alive(server.pid)) process.kill(server.pid, 'SIGKILL');
        await rm(parent, { recursive: true, force: true });
      }
    }, 180_000);
  },
);
