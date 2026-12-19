import { mkdir, mkdtemp, readdir, readFile, realpath, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { execFileAsync } from './child-process';
import { createDevApp } from './dev-server';
import { backupGit, hasHs1Backup } from './hs1-backup';
import type { MigrationJob, MigrationStart } from './migration-progress';
import { listServerCheckouts, openLocalProject, projectSessionRegistry, toolBinary } from './project-bridge';

/** Where workspaces go. HS2-PDB7MZ's owner check points it at a private directory. */
const liveTemp = () => process.env.HOTSHEET_MIGRATION_LIVE_TMP ?? (process.platform === 'darwin' ? '/tmp' : tmpdir());

/** Whether `pid` still runs. A process owned by another user still exists (EPERM). */
function running(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM';
  }
}

/**
 * HS2-PDB7MZ: wait for a stopped process to be gone. Node cannot wait on a process it did not
 * spawn, so this re-checks the real process with a growing interval (25 ms up to 250 ms). After
 * `graceMs` it escalates to SIGKILL and waits again, so the workspace is never removed under a live
 * server.
 */
async function waitForExit(pid: number, graceMs = 15_000): Promise<void> {
  for (const [signal, budget] of [
    [undefined, graceMs],
    ['SIGKILL', 5_000],
  ] as const) {
    if (signal && running(pid)) process.kill(pid, signal);
    for (let waited = 0, step = 25; running(pid) && waited < budget; waited += step, step = Math.min(250, step * 2))
      await new Promise((resolveWait) => setTimeout(resolveWait, step));
    if (!running(pid)) return;
  }
  throw new Error(`process ${String(pid)} did not exit`);
}

/** HS2-PDB7MZ: processes whose command line names this run's workspace (its servers and brokers). */
async function processesUsing(workspace: string): Promise<string[]> {
  if (process.platform === 'win32') return [];
  const { stdout } = await execFileAsync('ps', ['-eo', 'pid=,args=']);
  return stdout
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.includes(workspace) && !line.includes('ps -eo'));
}

/** The run that owns a workspace: written right after the workspace is made. */
const OWNER_FILE = 'owner.json';
/** A workspace without an owner file is older than the marker, or still being made by its run. */
const UNMARKED_STALE_MS = 60 * 60_000;

/**
 * HS2-27FZV7: remove the workspaces of earlier runs that were killed before their cleanup. Their
 * servers stopped with them (HS2-PDB7MZ), but the workspace (about 115 MB) stayed. A workspace is
 * reclaimed only when no process names it and its owner run is gone; one with no owner file only
 * once it is an hour old. A concurrent run's workspace is therefore never touched.
 */
async function reclaimStaleWorkspaces(parent: string): Promise<string[]> {
  const reclaimed: string[] = [];
  for (const name of await readdir(parent).catch(() => [] as string[])) {
    if (!name.startsWith('hs-migration-live-')) continue;
    const workspace = resolve(parent, name);
    const owner = await readFile(resolve(workspace, OWNER_FILE), 'utf8')
      .then((text) => (JSON.parse(text) as { pid?: number }).pid)
      .catch(() => undefined);
    const modified = (await stat(workspace).catch(() => undefined))?.mtimeMs;
    const stale =
      owner === undefined ? modified !== undefined && Date.now() - modified > UNMARKED_STALE_MS : !running(owner);
    if (!stale || (await processesUsing(workspace)).length > 0) continue;
    await rm(workspace, { recursive: true, force: true });
    reclaimed.push(workspace);
  }
  return reclaimed;
}

/** Real exporter, Rust importer, project server, source registration, job routes, and bare Git remote. */
describe.skipIf(process.env.HOTSHEET_LIVE_SERVER !== '1')('background migration through the real local servers', () => {
  it('keeps ownership across disconnect/rejoin and registers the source before verified backup', async () => {
    await reclaimStaleWorkspaces(liveTemp());
    const workspace = await realpath(await mkdtemp(resolve(liveTemp(), 'hs-migration-live-'))),
      root = resolve(workspace, 'project'),
      store = resolve(workspace, 'custom.hs2'),
      home = resolve(workspace, 'home'),
      legacyHome = resolve(workspace, 'legacy-home'),
      previousHome = process.env.HOTSHEET_HOME,
      previousLegacyHome = process.env.HOTSHEET_LEGACY_HOME,
      previousJobs = process.env.HOTSHEET_MIGRATION_JOBS,
      previousOwner = process.env.HOTSHEET_TEST_SERVER_OWNER_PID;
    // HS2-PDB7MZ: the bridge hands the server and its broker this worker's pid (HS2-BNGHKM), so they
    // stop when the worker dies, even when this test is interrupted and its cleanup never runs.
    process.env.HOTSHEET_TEST_SERVER_OWNER_PID = 'host';
    process.env.HOTSHEET_HOME = home;
    process.env.HOTSHEET_LEGACY_HOME = legacyHome;
    process.env.HOTSHEET_MIGRATION_JOBS = resolve(workspace, 'jobs');
    await writeFile(resolve(workspace, OWNER_FILE), JSON.stringify({ pid: process.pid }));
    await mkdir(root);
    try {
      await execFileAsync(
        'node',
        [
          '--input-type=module',
          '-e',
          `
        import { PGlite } from '@electric-sql/pglite';
        import { mkdirSync, writeFileSync } from 'node:fs';
        import { join } from 'node:path';
        const source = join(process.argv[1], '.hotsheet');
        mkdirSync(join(source, 'attachments'), { recursive: true });
        const db = new PGlite(join(source, 'db'));
        await db.exec("create table tickets (id serial primary key, ticket_number text, title text); create table attachments (id serial primary key,ticket_id int,original_filename text,stored_path text); insert into tickets(ticket_number,title) values ('HS-1','Background imported'); insert into attachments(ticket_id,original_filename,stored_path) values (1,'proof.txt','/old/machine/proof.txt');");
        await db.close();
        writeFileSync(join(source,'attachments/proof.txt'),'ACTUAL PAYLOAD');
      `,
          root,
        ],
        { cwd: resolve(process.cwd(), '../../migrator') },
      );
      const session = await openLocalProject(root),
        app = createDevApp();
      const start = async (input: MigrationStart) =>
        app.request('/__hotsheet/projects/migration-jobs', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(input),
        });
      const input: MigrationStart = { projectId: session.id, root, location: store, kind: 'import' };
      const startedResponse = await start(input);
      expect(startedResponse.status, await startedResponse.clone().text()).toBe(202);
      let job = (await startedResponse.json()) as MigrationJob;
      expect(job.status).toBe('running');
      expect(((await (await start(input)).json()) as MigrationJob).attempt).toBe(job.attempt);
      expect((await start({ ...input, location: resolve(workspace, 'other.hs2') })).status).toBe(409);
      const disconnected = new AbortController();
      disconnected.abort();
      await app.request(`/__hotsheet/projects/migration-jobs?root=${encodeURIComponent(root)}&after=${job.revision}`, {
        signal: disconnected.signal,
      });
      const phases = new Set<string>();
      const waitForTerminal = async () => {
        while (job.status === 'running') {
          const response = await app.request(
            `/__hotsheet/projects/migration-jobs?root=${encodeURIComponent(root)}&after=${job.revision}`,
          );
          job = ((await response.json()) as { job: MigrationJob }).job;
          phases.add(job.progress.phase);
        }
      };
      await waitForTerminal();
      expect(job.status, job.error).toBe('succeeded');
      expect(phases.size).toBeGreaterThan(2);
      expect(job.result).toMatchObject({ ticketStore: store, tickets: 1, attachments: 1, stores: [store] });
      expect((await listServerCheckouts()).find((checkout) => checkout.id === session.id)?.stores).toContain(store);
      expect((await readFile(resolve(root, '.hotsheet2/store'), 'utf8')).trim()).toBe(store);
      // The browser refreshes completion, then restores from the root alone after reload.
      for (const body of [{ root, ticketStore: job.store }, { root }]) {
        const reopened = await app.request('/__hotsheet/projects/open', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(body),
        });
        expect(reopened.status).toBe(201);
        expect(await reopened.json()).toMatchObject({
          stores: [store],
          hs1ImportCompleted: true,
          needsTicketSetup: false,
          needsHs1Migration: false,
        });
        expect(projectSessionRegistry().get(session.id)?.ticketStore).toBe(store);
        expect((await listServerCheckouts()).find((checkout) => checkout.id === session.id)?.stores).toEqual([store]);
      }
      expect(await hasHs1Backup(store, root)).toBe(false);
      await mkdir(legacyHome);
      await writeFile(
        resolve(legacyHome, 'projects.json'),
        JSON.stringify([resolve(root, '.hotsheet'), resolve(workspace, 'other/.hotsheet')]),
      );
      const mcpPath = resolve(root, '.mcp.json');
      // HS2-ZZQZPR: a config shared with other servers carries the portable HS2 entry
      // `hotsheet-mcp --project .` (02f17507b HS2-JPXM6R, docs/05 §5.1a). Every project open
      // refreshes setup, which rewrites an older `--path <store>` entry to that form, so the
      // cleanup assertions below pin the documented form rather than the legacy one.
      const hs2Entry = { command: 'hotsheet-mcp', args: ['--project', '.'] };
      await writeFile(
        mcpPath,
        JSON.stringify({
          mcpServers: {
            'hotsheet-channel-project': {
              command: 'legacy',
              args: ['channel.js', '--data-dir', resolve(root, '.hotsheet')],
            },
            hotsheet: hs2Entry,
          },
        }),
      );
      expect((await app.request(`/__hotsheet/projects/${session.id}/hs1-data`, { method: 'DELETE' })).status).toBe(400);
      expect(JSON.parse(await readFile(resolve(legacyHome, 'projects.json'), 'utf8'))).toHaveLength(2);
      // HS2-HSHT2G: the server hosting the imported store adds no ignore line of its own.
      expect(await backupGit(store, ['status', '--porcelain=v1', '--untracked-files=all', '--', '.gitignore'])).toBe(
        '',
      );
      // A store an older build left with an uncommitted ignore line still backs up: the job
      // commits Hot Sheet's own `.gitignore` before its readiness check.
      const ignore = resolve(store, '.gitignore'),
        current = await readFile(ignore, 'utf8'),
        legacy = current.replace(/^metrics\/local\/\n/m, '');
      await writeFile(ignore, legacy);
      await backupGit(store, ['commit', '-qm', 'Older build ignore rules', '--', '.gitignore']);
      await writeFile(ignore, `${legacy}metrics/local/\n`);
      const remote = resolve(workspace, 'backup.git');
      await backupGit(workspace, ['init', '--bare', remote]);
      job = (await (await start({ ...input, kind: 'backup', remote })).json()) as MigrationJob;
      expect(job.status).toBe('running');
      await waitForTerminal();
      expect(job.status, job.error).toBe('succeeded');
      // HS2-8SEWHJ: the URL entered for the backup is the store's saved origin.
      expect(await backupGit(store, ['remote', '-v'])).toContain(`origin\t${remote} (push)`);
      expect(await backupGit(store, ['config', '--get', 'hotsheet.backupOrigin'])).toBe(remote);
      expect(await hasHs1Backup(store, root)).toBe(true);
      expect(await readFile(resolve(root, '.hotsheet/attachments/proof.txt'), 'utf8')).toBe('ACTUAL PAYLOAD');
      expect((await app.request(`/__hotsheet/projects/${session.id}/hs1-data`, { method: 'DELETE' })).status).toBe(200);
      expect(JSON.parse(await readFile(resolve(legacyHome, 'projects.json'), 'utf8'))).toEqual([
        resolve(workspace, 'other/.hotsheet'),
      ]);
      const repairedMcp = JSON.parse(await readFile(mcpPath, 'utf8')) as {
        mcpServers: Record<string, { args: string[] }>;
      };
      expect(Object.keys(repairedMcp.mcpServers)).toEqual(['hotsheet']);
      expect(repairedMcp.mcpServers.hotsheet?.args).toEqual(hs2Entry.args);
      // Restoring the old app from its saved project list no longer opens this project.
      expect(JSON.parse(await readFile(resolve(legacyHome, 'projects.json'), 'utf8')) as string[]).not.toContain(
        resolve(root, '.hotsheet'),
      );
      // Older cleanup builds removed the database marker but left these registrations behind.
      await writeFile(
        resolve(legacyHome, 'projects.json'),
        JSON.stringify([resolve(root, '.hotsheet'), resolve(workspace, 'other/.hotsheet')]),
      );
      await writeFile(
        mcpPath,
        JSON.stringify({
          mcpServers: {
            'hotsheet-channel-project': { command: 'legacy', args: ['--data-dir', resolve(root, '.hotsheet')] },
            hotsheet: hs2Entry,
          },
        }),
      );
      const repairOpen = await app.request('/__hotsheet/projects/open', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ root }),
      });
      expect(await repairOpen.json()).toMatchObject({
        hs1ImportCompleted: true,
        hs1CleanupEligible: false,
        hs1RegistrationRepairAvailable: true,
      });
      await writeFile(resolve(legacyHome, 'instance.json'), JSON.stringify({ pid: process.pid }));
      expect((await app.request(`/__hotsheet/projects/${session.id}/hs1-data`, { method: 'DELETE' })).status).toBe(400);
      expect(JSON.parse(await readFile(resolve(legacyHome, 'projects.json'), 'utf8'))).toHaveLength(2);
      await rm(resolve(legacyHome, 'instance.json'));
      const repaired = await app.request(`/__hotsheet/projects/${session.id}/hs1-data`, { method: 'DELETE' });
      expect(repaired.status).toBe(200);
      expect(await repaired.json()).toEqual({ removed: [] });
      expect(JSON.parse(await readFile(resolve(legacyHome, 'projects.json'), 'utf8'))).toEqual([
        resolve(workspace, 'other/.hotsheet'),
      ]);
      const afterRepairMcp = JSON.parse(await readFile(mcpPath, 'utf8')) as {
        mcpServers: Record<string, { args: string[] }>;
      };
      expect(Object.keys(afterRepairMcp.mcpServers)).toEqual(['hotsheet']);
      expect(afterRepairMcp.mcpServers.hotsheet?.args).toEqual(hs2Entry.args);
      const repairedOpen = await app.request('/__hotsheet/projects/open', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ root }),
      });
      expect(await repairedOpen.json()).toMatchObject({ hs1RegistrationRepairAvailable: false });
      // Replaying terminal history must not undo an intentional later relink.
      const replacement = resolve(workspace, 'replacement.hs2');
      await mkdir(replacement);
      await execFileAsync(toolBinary(), ['-C', replacement, 'init', '--prefix', 'ALT']);
      await writeFile(resolve(root, '.hotsheet2/store'), `${replacement}\n`);
      const history = await app.request(`/__hotsheet/projects/migration-jobs?root=${encodeURIComponent(root)}`);
      expect(((await history.json()) as { job: MigrationJob }).job.store).toBe(store);
      const refreshed = await app.request('/__hotsheet/projects/open', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ root }),
      });
      expect(await refreshed.json()).toMatchObject({
        stores: [replacement],
        needsTicketSetup: false,
        hs1CleanupEligible: false,
      });
      expect(projectSessionRegistry().get(session.id)?.ticketStore).toBe(replacement);
      projectSessionRegistry().delete(session.id);
    } finally {
      const stopping: number[] = [];
      for (const name of await readdir(resolve(home, 'instances')).catch(() => [] as string[])) {
        if (!name.endsWith('.json')) continue;
        // A server that is shutting down removes its own file between the listing and this read (HS2-KKQQZT).
        const text = await readFile(resolve(home, 'instances', name), 'utf8').catch((error: unknown) => {
          if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
          throw error;
        });
        if (text === undefined) continue;
        const instance = JSON.parse(text) as { pid?: number };
        if (instance.pid) {
          try {
            process.kill(instance.pid, 'SIGTERM');
            stopping.push(instance.pid);
          } catch {
            /* Already stopped. */
          }
        }
      }
      // The fixture opens no terminals. Its detached broker intentionally outlives
      // server shutdown, so stop only brokers whose command owns this unique home.
      if (process.platform !== 'win32') {
        const { stdout } = await execFileAsync('ps', ['-eo', 'pid=,args=']);
        for (const line of stdout.split('\n')) {
          const match = line.trim().match(/^(\d+)\s+(.+)$/);
          if (match?.[2]?.includes(`--terminal-broker-process ${resolve(home, 'broker')}/`)) {
            try {
              process.kill(Number(match[1]), 'SIGTERM');
              stopping.push(Number(match[1]));
            } catch {
              /* Already stopped. */
            }
          }
        }
      }
      // HS2-PDB7MZ: removing the workspace under a server that is still shutting down left it
      // running, holding the deleted home. Wait for each one to be gone first.
      await Promise.all(stopping.map((pid) => waitForExit(pid)));
      if (previousOwner === undefined) delete process.env.HOTSHEET_TEST_SERVER_OWNER_PID;
      else process.env.HOTSHEET_TEST_SERVER_OWNER_PID = previousOwner;
      if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
      else process.env.HOTSHEET_HOME = previousHome;
      if (previousLegacyHome === undefined) delete process.env.HOTSHEET_LEGACY_HOME;
      else process.env.HOTSHEET_LEGACY_HOME = previousLegacyHome;
      if (previousJobs === undefined) delete process.env.HOTSHEET_MIGRATION_JOBS;
      else process.env.HOTSHEET_MIGRATION_JOBS = previousJobs;
      delete (process as typeof process & { __hotsheetMigrationJobs?: unknown }).__hotsheetMigrationJobs;
      await rm(workspace, { recursive: true, force: true });
    }
    // HS2-PDB7MZ: nothing this run started outlives it.
    expect(await processesUsing(workspace)).toEqual([]);
  }, 120_000);
});
