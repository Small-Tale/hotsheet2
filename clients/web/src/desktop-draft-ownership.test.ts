import { mkdir, mkdtemp, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { afterEach, describe, expect, it } from 'vitest';

import {
  collectDesktopDraftFilesCommand,
  createDesktopDraftOwnership,
  DESKTOP_DRAFT_FILES_DIRECTORY,
  DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY,
  DESKTOP_DRAFT_OWNERSHIP_FILE,
  type DesktopDraftOwnership,
  type DesktopDraftOwnershipOptions,
  type DesktopDraftSurvey,
  desktopRecordName,
  desktopTemporaryName,
  desktopTemporaryWriter,
  DraftOwnershipUnusable,
  processMayRun,
} from './desktop-draft-ownership';
import { desktopStorageBridge } from './desktop-storage-bridge';
import { DESKTOP_DRAFT_COLLECT_PATH, DESKTOP_DRAFT_FILES_PATH, DESKTOP_STORAGE_PATH } from './desktop-storage-contract';
import { DRAFT_FILE_SWEEP_DELAY_MS, PROJECT_SESSION_PREFIX } from './draft-file-collection';

// HS2-K17CD0: synthetic app-data directories and bytes only; no customer content.
// HS2-ZHRHKR: every ownership index connection a case opens is closed before its directory is
// removed; Windows refuses to unlink the open SQLite file (EBUSY).
const ownerships: DesktopDraftOwnership[] = [];
function owned(directory: string, options?: DesktopDraftOwnershipOptions) {
  const ownership = createDesktopDraftOwnership(directory, options);
  ownerships.push(ownership);
  return ownership;
}
const roots: string[] = [];
afterEach(async () => {
  await Promise.all(ownerships.splice(0).map((ownership) => ownership.close()));
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
});
async function appData() {
  const root = await mkdtemp(join(tmpdir(), 'hs2-k17cd0-'));
  roots.push(root);
  return join(root, 'preferences');
}
const origin = 'http://127.0.0.1:45678';
const draftUrl = (key: string) => `${origin}${DESKTOP_DRAFT_FILES_PATH}?key=${encodeURIComponent(key)}`;
const put = (bytes: Uint8Array<ArrayBuffer>) => ({
  method: 'PUT',
  headers: {
    'Content-Type': 'application/octet-stream',
    Origin: origin,
    'X-Hotsheet-Draft-Name': 'synthetic.bin',
    'X-Hotsheet-Draft-Type': 'application/x-synthetic',
    'X-Hotsheet-Draft-Modified': '1700000000000',
    'Content-Length': String(bytes.byteLength),
  },
  body: bytes,
});
const preference = (key: string, value: string | null, revision = 1) => ({
  method: 'PUT',
  headers: { 'Content-Type': 'application/json', Origin: origin },
  body: JSON.stringify({ key, value, clientId: 'synthetic', revision }),
});
const session = (ids: string[]) =>
  JSON.stringify({ composer: { attachments: ids.map((id) => ({ id, name: `${id}.bin` })) } });
/** A bridge whose owner lives in `pids`; `gone` lists pids the probe reports as ended. */
function bridge(directory: string, pids: number[], gone: Set<number>, extra: DesktopDraftOwnershipOptions = {}) {
  const ownership = owned(directory, {
    pids,
    processMayRun: (pid) => !gone.has(pid),
    ...extra,
  });
  return { ownership, app: desktopStorageBridge(directory, ownership) };
}
function planned(survey: DesktopDraftSurvey) {
  if (!survey.ok) throw new Error(survey.reason);
  return survey.plan;
}
const drafts = (directory: string) => join(directory, DESKTOP_DRAFT_FILES_DIRECTORY);
/** Pre-ownership records and the shared ownership index (HS2-ZK9RAG). */
const index = (directory: string) => join(directory, DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY);

describe('desktop draft ownership index (HS2-K17CD0)', () => {
  it('measures the unowned retention shape, then owns and releases it by process proof', async () => {
    const directory = await appData(),
      gone = new Set<number>(),
      keys = ['composer:project-a:one', 'composer:project-a:two', 'not-working:project-b:three'];
    // Three 1 MiB records from three bridge processes, none referenced by a saved session.
    for (const [index, key] of keys.entries()) {
      const { app, ownership } = bridge(directory, [1000 + index, 2000], gone);
      expect((await app.request(draftUrl(key), put(new Uint8Array(1024 * 1024).fill(index)))).status).toBe(204);
      await ownership.close();
    }
    const names = (await readdir(drafts(directory))).filter((name) => name.endsWith('.draft'));
    const bytes = (await Promise.all(names.map((name) => stat(join(drafts(directory), name))))).reduce(
      (sum, entry) => sum + entry.size,
      0,
    );
    // The RR4PMF shape: three 1 MiB records plus their small metadata framing (3146096 bytes here).
    expect(names).toHaveLength(3);
    expect(bytes - 3 * 1024 * 1024).toBeGreaterThan(0);
    expect(bytes - 3 * 1024 * 1024).toBeLessThan(3 * 200);
    const observer = bridge(directory, [3000], gone).ownership;
    // While the shell (pid 2000) lives, every bridge owner is live, so nothing is unreferenced.
    const live = planned(await observer.inspect());
    expect([[...live.referenced].sort(), live.putMarks]).toEqual([[...keys].sort(), []]);
    // Bridges and shell gone: every owner is removable and each record starts its wait.
    for (const pid of [1000, 1001, 1002, 2000]) gone.add(pid);
    const plan = planned(await observer.inspect());
    expect(plan.deleteHolders).toHaveLength(3);
    expect(plan.putMarks.map((mark) => mark.key).sort()).toEqual(keys.sort());
    // Inspection is a dry run: nothing changed.
    expect(planned(await observer.inspect()).deleteHolders).toHaveLength(3);
  });

  it('keeps keys saved sessions reference and records it cannot read', async () => {
    const directory = await appData(),
      gone = new Set([1]),
      { app } = bridge(directory, [1], gone),
      referenced = 'composer:project-a:kept';
    await app.request(draftUrl(referenced), put(new Uint8Array([1])));
    await app.request(
      `${origin}${DESKTOP_STORAGE_PATH}`,
      preference(`${PROJECT_SESSION_PREFIX}project-a`, session(['kept'])),
    );
    // A truncated record and a record filed under another key are kept as unknown.
    await writeFile(
      join(drafts(directory), `${desktopRecordName('composer:p:truncated')}.draft`),
      Buffer.from([0, 0, 1]),
    );
    const misfiled = Buffer.from(JSON.stringify({ key: 'composer:p:x', name: 'x', type: '', lastModified: 0 })),
      length = Buffer.alloc(4);
    length.writeUInt32BE(misfiled.length);
    await writeFile(
      join(drafts(directory), `${desktopRecordName('composer:p:y')}.draft`),
      Buffer.concat([length, misfiled]),
    );
    const plan = planned(await bridge(directory, [2], new Set()).ownership.inspect());
    expect(plan.referenced).toEqual([referenced]);
    expect(plan.unknown).toHaveLength(2);
    expect([plan.putMarks, plan.deleteFiles]).toEqual([[], []]);
  });

  it('blocks collection on malformed, misfiled or unknown-version sessions and owners', async () => {
    const cases: [string, (directory: string) => Promise<void>][] = [
      [
        'a project session has an unknown version',
        async (directory) => {
          await bridge(directory, [1], new Set()).app.request(
            `${origin}${DESKTOP_STORAGE_PATH}`,
            preference('hotsheet.workspace.project-session.v9.p', '{}'),
          );
        },
      ],
      [
        'a composer draft holds a malformed attachment reference',
        async (directory) => {
          await bridge(directory, [1], new Set()).app.request(
            `${origin}${DESKTOP_STORAGE_PATH}`,
            preference(`${PROJECT_SESSION_PREFIX}p`, JSON.stringify({ composer: { attachments: [{ id: 'x' }] } })),
          );
        },
      ],
      [
        'a saved preference is malformed',
        async (directory) => {
          await mkdir(directory, { recursive: true });
          await writeFile(join(directory, `${desktopRecordName('hotsheet.x')}.json`), '{"key":');
        },
      ],
      [
        'a saved preference is filed under another key',
        async (directory) => {
          await mkdir(directory, { recursive: true });
          await writeFile(
            join(directory, `${desktopRecordName('hotsheet.x')}.json`),
            JSON.stringify({ key: `${PROJECT_SESSION_PREFIX}p`, value: session([]) }),
          );
        },
      ],
      [
        'an owner record is malformed or of an unknown version',
        async (directory) => {
          const { ownership } = bridge(directory, [1], new Set());
          await ownership.exclusive((db) => {
            db.prepare('INSERT INTO holders (id, record) VALUES (?, ?)').run('future', '{"schema":"x","version":2}');
          });
        },
      ],
    ];
    for (const [reason, arrange] of cases) {
      const directory = await appData();
      await arrange(directory);
      expect(await bridge(directory, [2], new Set()).ownership.inspect()).toEqual({
        ok: false,
        reason,
        interrupted: [],
      });
    }
  });

  it('blocks on in-flight or interrupted saves and names only proven-dead writers', async () => {
    const directory = await appData(),
      name = desktopRecordName('composer:p:f'),
      ownership = bridge(directory, [1], new Set([77])).ownership;
    await mkdir(drafts(directory), { recursive: true });
    expect(desktopTemporaryWriter(desktopTemporaryName(name, 77))).toBe(77);
    expect(desktopTemporaryWriter(`${name}.legacy.tmp`)).toBeUndefined();
    // A legacy temporary names no writer: it may still be in flight.
    await writeFile(join(drafts(directory), `${name}.0f5c1b1e-1111-4222-8333-944445555666.tmp`), '');
    expect(await ownership.inspect()).toMatchObject({
      ok: false,
      reason: 'a draft or session save is still in progress',
    });
    await rm(drafts(directory), { recursive: true });
    await mkdir(drafts(directory), { recursive: true });
    // A live writer's temporary is in flight; a dead writer's is an interrupted save.
    await writeFile(join(directory, desktopTemporaryName(name, process.pid)), '');
    expect(await ownership.inspect()).toMatchObject({
      ok: false,
      reason: 'a draft or session save is still in progress',
    });
    for (const entry of await readdir(directory)) if (entry.endsWith('.tmp')) await rm(join(directory, entry));
    const interrupted = join(drafts(directory), desktopTemporaryName(name, 77));
    await writeFile(interrupted, 'partial');
    expect(await ownership.inspect()).toEqual({
      ok: false,
      reason: 'an interrupted save was found',
      interrupted: [interrupted],
    });
  });

  it('refuses an index of another version: saves fail closed, reads, removals and preferences go on', async () => {
    const directory = await appData(),
      key = 'composer:project-a:file',
      first = bridge(directory, [1], new Set());
    expect((await first.app.request(draftUrl(key), put(new Uint8Array([4])))).status).toBe(204);
    await first.ownership.close();
    const db = new DatabaseSync(join(index(directory), DESKTOP_DRAFT_OWNERSHIP_FILE));
    db.prepare("UPDATE meta SET value = '2' WHERE name = 'version'").run();
    db.close();
    const { app, ownership } = bridge(directory, [1], new Set());
    await expect(ownership.inspect()).rejects.toBeInstanceOf(DraftOwnershipUnusable);
    expect((await app.request(draftUrl('composer:project-a:new'), put(new Uint8Array([5])))).status).toBe(500);
    expect((await app.request(draftUrl(key))).status).toBe(200);
    expect((await app.request(`${origin}${DESKTOP_STORAGE_PATH}`, preference('hotsheet.layout', 'x'))).status).toBe(
      204,
    );
    expect((await app.request(draftUrl(key), { method: 'DELETE', headers: { Origin: origin } })).status).toBe(204);
    expect((await readdir(drafts(directory))).filter((name) => name.endsWith('.draft'))).toEqual([]);
  });

  it('refuses a corrupt index and one of an unknown shape', async () => {
    for (const arrange of [
      (path: string) => writeFile(path, 'not a database at all, synthetic bytes only'),
      async (path: string) => {
        await mkdir(join(path, '..'), { recursive: true });
        const db = new DatabaseSync(path);
        db.exec('CREATE TABLE other (x)');
        db.close();
      },
    ]) {
      const directory = await appData();
      await mkdir(index(directory), { recursive: true });
      await arrange(join(index(directory), DESKTOP_DRAFT_OWNERSHIP_FILE));
      const { app, ownership } = bridge(directory, [1], new Set());
      await expect(ownership.inspect()).rejects.toBeInstanceOf(DraftOwnershipUnusable);
      expect((await app.request(draftUrl('composer:p:f'), put(new Uint8Array([1])))).status).toBe(500);
    }
  });

  it('unowns and unmarks a removed key and re-owns a loaded one', async () => {
    const directory = await appData(),
      gone = new Set<number>(),
      key = 'composer:project-a:file',
      { app, ownership } = bridge(directory, [5], gone, { now: () => 0 });
    await app.request(draftUrl(key), put(new Uint8Array([1])));
    await ownership.exclusive((db) => {
      db.prepare('INSERT INTO marks (key, record) VALUES (?, ?)').run(key, JSON.stringify({ version: 1, since: 0 }));
    });
    // Loading owns the key again and clears its mark.
    expect((await app.request(draftUrl(key))).status).toBe(200);
    const marks = () =>
      ownership.exclusive((db) =>
        db
          .prepare('SELECT key FROM marks')
          .all()
          .map((row) => row.key),
      );
    expect(await marks()).toEqual([]);
    await app.request(draftUrl(key), { method: 'DELETE', headers: { Origin: origin } });
    const record = await ownership.exclusive(
      (db) => db.prepare('SELECT record FROM holders WHERE id = ?').get(ownership.id)?.record,
    );
    expect(JSON.parse(String(record))).toMatchObject({ proof: 'process', pids: [5], keys: [] });
    // With its owner ended, nothing remains to collect.
    gone.add(5);
    const plan = planned(
      await owned(directory, {
        processMayRun: () => false,
        sweepDelayMs: DRAFT_FILE_SWEEP_DELAY_MS,
      }).inspect(),
    );
    expect([plan.deleteHolders, plan.putMarks, plan.deleteFiles]).toEqual([[ownership.id], [], []]);
  });

  it('reports a process as possibly running unless the system says it does not exist', () => {
    expect(processMayRun(process.pid)).toBe(true);
    // The highest pid any platform assigns is far below this.
    expect(processMayRun(2 ** 30)).toBe(false);
  });
});

describe('desktop draft collection (HS2-RR4PMF)', () => {
  const DAY = DRAFT_FILE_SWEEP_DELAY_MS;
  const records = async (directory: string) =>
    (await readdir(drafts(directory))).filter((name) => name.endsWith('.draft')).length;

  it('marks first, deletes only after a later proof past the delay, and keeps referenced records', async () => {
    let clock = 10 * DAY;
    const directory = await appData(),
      gone = new Set<number>(),
      writer = bridge(directory, [41, 42], gone),
      orphan = 'composer:project-a:orphan',
      kept = 'composer:project-a:kept';
    await writer.app.request(draftUrl(orphan), put(new Uint8Array(1024)));
    await writer.app.request(draftUrl(kept), put(new Uint8Array(8)));
    await writer.app.request(
      `${origin}${DESKTOP_STORAGE_PATH}`,
      preference(`${PROJECT_SESSION_PREFIX}project-a`, session(['kept'])),
    );
    await writer.ownership.close();
    const collector = owned(directory, {
      pids: [43],
      processMayRun: (pid) => !gone.has(pid),
      now: () => clock,
    });
    // The writer's shell lives: nothing is unreferenced.
    expect(await collector.collect()).toMatchObject({ status: 'collected', deleted: [], marked: [], removedOwners: 0 });
    gone.add(41).add(42);
    expect(await collector.collect()).toEqual({
      status: 'collected',
      deleted: [],
      marked: [orphan],
      kept: 1,
      removedOwners: 1,
    });
    clock += DAY - 1;
    expect(await collector.collect()).toMatchObject({ deleted: [], marked: [] });
    expect(await records(directory)).toBe(2);
    clock += 1;
    expect(await collector.collect()).toMatchObject({ status: 'collected', deleted: [orphan], marked: [] });
    expect(await records(directory)).toBe(1);
    // Idempotent afterwards.
    expect(await collector.collect()).toEqual({
      status: 'collected',
      deleted: [],
      marked: [],
      kept: 1,
      removedOwners: 0,
    });
  });

  it('never deletes on the delay alone: a restore between the mark and the proof keeps the record', async () => {
    let clock = 0;
    const directory = await appData(),
      gone = new Set([7]),
      key = 'not-working:project-b:file',
      first = bridge(directory, [7], gone, { now: () => clock });
    await first.app.request(draftUrl(key), put(new Uint8Array([1])));
    expect(await first.ownership.collect()).toMatchObject({ marked: [key] });
    // Another live window restores the record before the delay ends.
    const window = bridge(directory, [8], new Set(), { now: () => clock });
    expect((await window.app.request(draftUrl(key))).status).toBe(200);
    clock += 2 * DAY;
    expect(await window.ownership.collect()).toMatchObject({ status: 'collected', deleted: [], marked: [] });
    expect(await records(directory)).toBe(1);
  });

  it('aborts without deleting on any doubt and clears a proven-dead writer’s temporary', async () => {
    let clock = 0;
    const directory = await appData(),
      gone = new Set([9, 77]),
      key = 'composer:project-c:file',
      { app, ownership } = bridge(directory, [9], gone, { now: () => clock, sweepDelayMs: 0 });
    await app.request(draftUrl(key), put(new Uint8Array([1])));
    expect(await ownership.collect()).toMatchObject({ marked: [key] });
    const interrupted = join(drafts(directory), desktopTemporaryName(desktopRecordName(key), 77));
    await writeFile(interrupted, 'partial');
    clock += 1;
    expect(await ownership.collect()).toEqual({ status: 'aborted', reason: 'an interrupted save was found' });
    expect(await records(directory)).toBe(1);
    await expect(stat(interrupted)).rejects.toThrow();
    // A malformed session blocks the next run too; once it is valid again the proof completes.
    await app.request(`${origin}${DESKTOP_STORAGE_PATH}`, preference(`${PROJECT_SESSION_PREFIX}p`, '{'));
    expect(await ownership.collect()).toMatchObject({ status: 'aborted' });
    expect(await records(directory)).toBe(1);
    await app.request(`${origin}${DESKTOP_STORAGE_PATH}`, preference(`${PROJECT_SESSION_PREFIX}p`, session([]), 2));
    expect(await ownership.collect()).toMatchObject({ status: 'collected', deleted: [key] });
  });

  it('answers the page with the bridge’s own collection and refuses another origin', async () => {
    const directory = await appData(),
      { app } = bridge(directory, [1], new Set());
    const collect = (headers: Record<string, string>) =>
      app.request(`${origin}${DESKTOP_DRAFT_COLLECT_PATH}`, { method: 'POST', headers });
    expect((await collect({ Origin: 'http://127.0.0.1:1' })).status).toBe(403);
    const response = await collect({ Origin: origin });
    expect(response.status).toBe(200);
    expect(await response.json()).toEqual({ status: 'collected', deleted: [], marked: [], kept: 0, removedOwners: 0 });
    // An unusable index answers an aborted run, never an error page.
    await writeFile(join(index(directory), DESKTOP_DRAFT_OWNERSHIP_FILE), 'synthetic corruption');
    const other = bridge(directory, [1], new Set());
    expect(
      await (
        await other.app.request(`${origin}${DESKTOP_DRAFT_COLLECT_PATH}`, {
          method: 'POST',
          headers: { Origin: origin },
        })
      ).json(),
    ).toMatchObject({ status: 'aborted' });
  });

  it('runs the same collection headless against an explicit directory only', async () => {
    expect(await collectDesktopDraftFilesCommand(undefined)).toMatchObject({ code: 2 });
    expect(await collectDesktopDraftFilesCommand(join(tmpdir(), 'hs2-rr4pmf-missing-directory'))).toMatchObject({
      code: 2,
    });
    const directory = await appData();
    await mkdir(directory, { recursive: true });
    const result = await collectDesktopDraftFilesCommand(directory);
    expect([result.code, JSON.parse(result.output)]).toEqual([
      0,
      { status: 'collected', deleted: [], marked: [], kept: 0, removedOwners: 0 },
    ]);
    await writeFile(join(directory, `${desktopRecordName('hotsheet.bad')}.json`), '{');
    expect(await collectDesktopDraftFilesCommand(directory)).toEqual({
      code: 1,
      output: JSON.stringify({ status: 'aborted', reason: 'a saved preference is malformed' }),
    });
  });
});

describe('records of an older, pre-ownership build (HS2-ZK9RAG)', () => {
  /** A record exactly as a pre-ownership build wrote it, under the legacy directory. */
  async function legacyRecord(directory: string, key: string, bytes: Uint8Array) {
    const header = Buffer.from(
        JSON.stringify({ key, name: 'synthetic.bin', type: 'application/x-synthetic', lastModified: 1700000000000 }),
      ),
      length = Buffer.alloc(4);
    length.writeUInt32BE(header.length);
    await mkdir(index(directory), { recursive: true });
    await writeFile(join(index(directory), `${desktopRecordName(key)}.draft`), Buffer.concat([length, header, bytes]));
  }

  it('saves only where older builds never look, and never surveys or collects the legacy directory', async () => {
    const directory = await appData(),
      gone = new Set([5]),
      { app, ownership } = bridge(directory, [5], gone, { sweepDelayMs: 0 }),
      older = 'composer:project-a:older',
      newer = 'composer:project-a:newer';
    await legacyRecord(directory, older, new Uint8Array([1, 2, 3]));
    // An older build's in-flight save names no writer; it does not block this directory's sweep.
    await writeFile(join(index(directory), `${desktopRecordName(older)}.0f5c1b1e-1111-4222-8333-944445555666.tmp`), '');
    expect((await app.request(draftUrl(newer), put(new Uint8Array([4])))).status).toBe(204);
    expect(await readdir(drafts(directory))).toEqual([`${desktopRecordName(newer)}.draft`]);
    expect((await readdir(index(directory))).filter((name) => name.endsWith('.draft'))).toEqual([
      `${desktopRecordName(older)}.draft`,
    ]);
    // Owned by a process that has since gone: the newer record is marked, then deleted.
    expect(await ownership.collect()).toMatchObject({ status: 'collected', marked: [newer], deleted: [] });
    expect(await ownership.collect()).toMatchObject({ status: 'collected', marked: [], deleted: [newer] });
    expect(await ownership.collect()).toEqual({
      status: 'collected',
      deleted: [],
      marked: [],
      kept: 0,
      removedOwners: 0,
    });
    expect((await readdir(index(directory))).filter((name) => name.endsWith('.draft'))).toHaveLength(1);
  });

  it('restores an older build’s record, prefers a newer one, and removes both', async () => {
    const directory = await appData(),
      { app } = bridge(directory, [1], new Set()),
      key = 'not-working:project-b:file';
    await legacyRecord(directory, key, new Uint8Array([9, 9]));
    const restored = await app.request(draftUrl(key), { headers: { Origin: origin } });
    expect([restored.status, new Uint8Array(await restored.arrayBuffer())]).toEqual([200, new Uint8Array([9, 9])]);
    expect((await app.request(draftUrl(key), put(new Uint8Array([7])))).status).toBe(204);
    const newer = await app.request(draftUrl(key), { headers: { Origin: origin } });
    expect(new Uint8Array(await newer.arrayBuffer())).toEqual(new Uint8Array([7]));
    expect((await app.request(draftUrl(key), { method: 'DELETE', headers: { Origin: origin } })).status).toBe(204);
    expect((await app.request(draftUrl(key), { headers: { Origin: origin } })).status).toBe(404);
    for (const folder of [drafts(directory), index(directory)])
      expect((await readdir(folder)).filter((name) => name.endsWith('.draft'))).toEqual([]);
  });
});
