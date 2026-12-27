import type { ChildProcessWithoutNullStreams } from 'node:child_process';
import { mkdtemp, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

import { build } from 'esbuild';
import { afterAll, afterEach, beforeAll, describe, expect, it } from 'vitest';

import { spawn } from './child-process';
import { DESKTOP_DRAFT_FILES_DIRECTORY, desktopRecordName } from './desktop-draft-ownership';

/**
 * HS2-K17CD0: real bridge processes sharing one synthetic app-data directory. Each child runs the
 * shipped bridge and ownership modules (bundled once per suite) and answers JSON commands on stdin,
 * so the SQLite write lock, process-id proofs and crash recovery are exercised across processes.
 * Disposable synthetic data only.
 */

const CHILD = String.raw`
import { spawn } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';

const [bundle, directory, role] = process.argv.slice(2);
const send = (message) => process.stdout.write(JSON.stringify(message) + '\n');
const answer = (run) =>
  createInterface({ input: process.stdin }).on('line', (line) => {
    const command = JSON.parse(line);
    run(command).then(
      (result) => send({ id: command.id, done: true, ...result }),
      (error) => send({ id: command.id, done: true, error: String(error) }),
    );
  });
if (role === 'legacy') {
  // HS2-ZK9RAG: a stand-in for a pre-ownership desktop build (HS2-791W19 up to HS2-K17CD0's
  // parent). Like that build it keeps no owner index and computes record paths only under
  // draft-files-v1, writing a temporary with no writer pid and renaming it over the record.
  const drafts = join(directory, 'draft-files-v1'),
    named = (key) => createHash('sha256').update(key).digest('hex'),
    releases = new Map();
  const commit = async (folder, name, extension, contents, held) => {
    await mkdir(folder, { recursive: true, mode: 0o700 });
    const temporary = join(folder, name + '.' + randomUUID() + '.tmp');
    try {
      await writeFile(temporary, contents, { mode: 0o600, flag: 'wx' });
      if (held) await held();
      await rename(temporary, join(folder, name + extension));
    } finally {
      await rm(temporary, { force: true });
    }
  };
  answer(async (command) => {
    const name = named(command.key ?? '');
    switch (command.op) {
      case 'put': {
        const metadata = Buffer.from(JSON.stringify({ key: command.key, name: 'synthetic.bin', type: 'application/x-synthetic', lastModified: 1700000000000 })),
          length = Buffer.alloc(4);
        length.writeUInt32BE(metadata.length);
        const contents = Buffer.concat([length, metadata, new Uint8Array(command.size).fill(3)]);
        const held = command.held
          ? () => new Promise((resolve) => { releases.set(command.key, resolve); send({ id: command.id, event: 'uploading' }); })
          : undefined;
        await commit(drafts, name, '.draft', contents, held);
        return { status: 204 };
      }
      case 'release':
        releases.get(command.key)();
        return {};
      case 'get':
        try {
          const record = await readFile(join(drafts, name + '.draft'));
          return { status: 200, size: record.length - 4 - record.readUInt32BE(0) };
        } catch {
          return { status: 404, size: 0 };
        }
      case 'pref':
        await commit(directory, named(command.key), '.json', JSON.stringify({ key: command.key, value: command.value }));
        return { status: 204 };
      default:
        return { error: 'unknown op' };
    }
  });
  send({ ready: true, pid: process.pid, ppid: process.ppid });
} else if (role === 'host') {
  // A stand-in desktop shell: the bridge it launches shares the test's pipes and names it as ppid.
  const bridge = spawn(process.execPath, [process.argv[1], bundle, directory, 'bridge'], { stdio: 'inherit' });
  bridge.on('error', () => process.exit(1));
  setInterval(() => undefined, 1 << 30);
} else {
  const { createDesktopDraftOwnership, desktopRecordName, desktopStorageBridge, desktopTemporaryName, DESKTOP_DRAFT_FILES_DIRECTORY } = await import(pathToFileURL(bundle).href);
  const ownership = createDesktopDraftOwnership(directory, {
      onBusy: () => send({ event: 'busy' }),
      sweepDelayMs: process.env.SYNTHETIC_SWEEP_DELAY_MS ? Number(process.env.SYNTHETIC_SWEEP_DELAY_MS) : undefined,
    }),
    app = desktopStorageBridge(directory, ownership),
    origin = 'http://127.0.0.1:45678',
    releases = new Map(),
    gates = new Map();
  const url = (key) => origin + '/__hotsheet/desktop-draft-files?key=' + encodeURIComponent(key);
  const headers = (size) => ({
    'Content-Type': 'application/octet-stream',
    Origin: origin,
    'X-Hotsheet-Draft-Name': 'synthetic.bin',
    'X-Hotsheet-Draft-Type': 'application/x-synthetic',
    'X-Hotsheet-Draft-Modified': '1700000000000',
    'Content-Length': String(size),
  });
  const run = async (command) => {
    switch (command.op) {
      case 'put': {
        const bytes = new Uint8Array(command.size).fill(7);
        if (!command.held) return { status: (await app.request(url(command.key), { method: 'PUT', headers: headers(command.size), body: bytes })).status };
        let release;
        const body = new ReadableStream({ start(controller) { release = () => { controller.enqueue(bytes); controller.close(); }; } });
        releases.set(command.key, () => release());
        const response = app.request(url(command.key), { method: 'PUT', headers: headers(command.size), body, duplex: 'half' });
        send({ id: command.id, event: 'uploading' });
        return { status: (await response).status };
      }
      case 'release':
        releases.get(command.key)();
        return {};
      case 'get': {
        const response = await app.request(url(command.key), { headers: { Origin: origin } });
        return { status: response.status, size: response.status === 200 ? (await response.arrayBuffer()).byteLength : 0 };
      }
      case 'delete':
        return { status: (await app.request(url(command.key), { method: 'DELETE', headers: { Origin: origin } })).status };
      case 'pref':
        return {
          status: (await app.request(origin + '/__hotsheet/desktop-storage', {
            method: 'PUT',
            headers: { 'Content-Type': 'application/json', Origin: origin },
            body: JSON.stringify({ key: command.key, value: command.value, clientId: 'synthetic', revision: command.revision ?? 1 }),
          })).status,
        };
      case 'collect':
        return { result: await ownership.collect() };
      case 'inspect':
        try {
          return { survey: await ownership.inspect() };
        } catch (error) {
          return { error: error instanceof Error ? error.constructor.name + ': ' + error.message : String(error) };
        }
      case 'lock':
        await ownership.exclusive(() => new Promise((resolve) => { gates.set(command.name, resolve); send({ id: command.id, event: 'locked' }); }));
        return {};
      case 'unlock':
        gates.get(command.name)();
        return {};
      case 'crash-in-transaction':
        await ownership.exclusive((db) => {
          db.prepare('INSERT OR REPLACE INTO holders (id, record) VALUES (?, ?)').run('crashed', '{}');
          process.kill(process.pid, 'SIGKILL');
          return new Promise(() => undefined);
        });
        return {};
      case 'crash-temp': {
        const drafts = join(directory, DESKTOP_DRAFT_FILES_DIRECTORY);
        await ownership.hold([command.key]);
        await writeFile(join(drafts, desktopTemporaryName(desktopRecordName(command.key))), 'partial');
        process.kill(process.pid, 'SIGKILL');
        return {};
      }
      default:
        return { error: 'unknown op' };
    }
  };
  answer(run);
  send({ ready: true, pid: process.pid, ppid: process.ppid });
}
`;

let workspace: string, bundle: string, script: string;
beforeAll(async () => {
  workspace = await mkdtemp(join(tmpdir(), 'hs2-k17cd0-processes-'));
  bundle = join(workspace, 'bridge.mjs');
  script = join(workspace, 'child.mjs');
  await build({
    stdin: {
      contents: "export * from './desktop-storage-bridge'; export * from './desktop-draft-ownership';",
      resolveDir: resolve(import.meta.dirname),
      loader: 'ts',
    },
    bundle: true,
    platform: 'node',
    format: 'esm',
    target: 'node22',
    outfile: bundle,
    logLevel: 'silent',
  });
  await writeFile(script, CHILD);
});
afterAll(async () => {
  await rm(workspace, { recursive: true, force: true });
});

interface Bridge {
  pid: number;
  ppid: number;
  process: ChildProcessWithoutNullStreams;
  send(command: Record<string, unknown>): Promise<Record<string, unknown>>;
  /** Resolves when this bridge next finds another process holding the transaction. */
  busy(): Promise<void>;
  /** Resolves on the command's first progress event (`uploading`, `locked`). */
  event(command: Record<string, unknown>): { event: Promise<void>; done: Promise<Record<string, unknown>> };
}
const children: ChildProcessWithoutNullStreams[] = [];
/** A stand-in shell's own bridge child, which the test process did not spawn itself. */
const grandchildren = new Set<number>();
const roots: string[] = [];
afterEach(async () => {
  // HS2-ZHRHKR: a live bridge holds the ownership index open, and Windows refuses to remove an open
  // file (EBUSY), so every process a case started is gone before its app data is removed.
  const running = children.splice(0).filter((child) => child.exitCode === null && child.signalCode === null),
    orphans = [...grandchildren];
  grandchildren.clear();
  const ended = running.map((child) => new Promise((resolve) => child.once('exit', resolve)));
  for (const child of running) child.kill('SIGKILL');
  for (const pid of orphans) {
    try {
      process.kill(pid, 'SIGKILL');
    } catch {
      // Already gone.
    }
  }
  await Promise.all([...ended, ...orphans.map((pid) => exited(pid))]);
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
});
async function appData() {
  const root = await mkdtemp(join(tmpdir(), 'hs2-k17cd0-app-data-'));
  roots.push(root);
  return join(root, 'browser-preferences-v1');
}

/** Start a bridge process; `host` launches it through a stand-in shell process instead. */
function launch(
  directory: string,
  role: 'bridge' | 'host' | 'legacy' = 'bridge',
  sweepDelayMs?: number,
): Promise<Bridge> {
  const child = spawn(process.execPath, ['--no-warnings', script, bundle, directory, role], {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, SYNTHETIC_SWEEP_DELAY_MS: sweepDelayMs === undefined ? '' : String(sweepDelayMs) },
  });
  children.push(child);
  let next = 0;
  const waiting = new Map<number, { event?: () => void; done: (message: Record<string, unknown>) => void }>();
  const busy: (() => void)[] = [];
  return new Promise((resolveReady, rejectReady) => {
    child.once('exit', (code) => {
      rejectReady(new Error(`bridge exited with ${String(code)}`));
    });
    createInterface({ input: child.stdout }).on('line', (line) => {
      const message = JSON.parse(line) as Record<string, unknown>;
      if (message.ready) {
        if (message.pid !== child.pid) grandchildren.add(message.pid as number);
        const bridge: Bridge = {
          pid: message.pid as number,
          ppid: message.ppid as number,
          process: child,
          send: (command) => bridge.event(command).done,
          busy: () =>
            new Promise((resolve) => {
              busy.push(resolve);
            }),
          event(command) {
            const id = ++next;
            let event!: () => void;
            const progressed = new Promise<void>((resolve) => {
              event = resolve;
            });
            const done = new Promise<Record<string, unknown>>((resolve) => {
              waiting.set(id, { event, done: resolve });
            });
            child.stdin.write(`${JSON.stringify({ ...command, id })}\n`);
            return { event: progressed, done };
          },
        };
        resolveReady(bridge);
        return;
      }
      if (message.event === 'busy') {
        for (const resolve of busy.splice(0)) resolve();
        return;
      }
      const pending = waiting.get(message.id as number);
      if (!pending) return;
      if (message.done) {
        waiting.delete(message.id as number);
        pending.done(message);
      } else pending.event?.();
    });
  });
}
function exited(pid: number): Promise<void> {
  return new Promise((resolve) => {
    const check = () => {
      try {
        process.kill(pid, 0);
        setTimeout(check, 10);
      } catch {
        resolve();
      }
    };
    check();
  });
}
const session = (ids: string[]) =>
  JSON.stringify({
    composer: { text: '', attachments: ids.map((id) => ({ id, name: `${id}.bin` })) },
  });
type Survey = { ok: boolean; reason?: string; plan?: Record<string, string[]>; interrupted?: string[] };
const survey = async (bridge: Bridge) => (await bridge.send({ op: 'inspect' })).survey as Survey;

describe('desktop draft ownership across bridge processes (HS2-K17CD0)', () => {
  it('serializes every bridge behind one cross-process transaction', async () => {
    const directory = await appData(),
      [first, second] = await Promise.all([launch(directory), launch(directory)]);
    // Create the index first so the lock below is the only contention.
    expect((await first.send({ op: 'pref', key: 'hotsheet.synthetic', value: '1' })).status).toBe(204);
    const locked = first.event({ op: 'lock', name: 'held' });
    await locked.event;
    let saved = false;
    const waiting = second.busy();
    const save = second.send({ op: 'put', key: 'composer:project-a:file', size: 8 }).then((result) => {
      saved = true;
      return result;
    });
    // The second process finds the transaction taken and cannot commit while the first holds it.
    await waiting;
    expect(saved).toBe(false);
    expect(await readdir(join(directory, DESKTOP_DRAFT_FILES_DIRECTORY)).catch(() => [])).not.toContain(
      `${desktopRecordName('composer:project-a:file')}.draft`,
    );
    await first.send({ op: 'unlock', name: 'held' });
    await locked.done;
    expect((await save).status).toBe(204);
  });

  it('completes contended saves, removals, session writes and surveys from several processes', async () => {
    const directory = await appData(),
      bridges = await Promise.all([launch(directory), launch(directory), launch(directory)]);
    const results = await Promise.all(
      bridges.flatMap((bridge, index) =>
        Array.from({ length: 12 }, async (_, item) => {
          const key = `composer:project-${String(index)}:file-${String(item)}`;
          const saved = await bridge.send({ op: 'put', key, size: 64 });
          const session = await bridge.send({
            op: 'pref',
            key: `hotsheet.workspace.project-session.v1.project-${String(index)}`,
            value: JSON.stringify({ composer: { attachments: [] } }),
            revision: item + 1,
          });
          const surveyed = await bridge.send({ op: 'inspect' });
          const removed = item % 2 ? await bridge.send({ op: 'delete', key }) : { status: 204 };
          return [saved.status, session.status, (surveyed.survey as Survey).ok, removed.status];
        }),
      ),
    );
    expect(results).toEqual(Array.from({ length: 36 }, () => [204, 204, true, 204]));
    const final = await survey(bridges[0]);
    expect(final.plan?.referenced).toHaveLength(18);
  });

  it('keeps an upload owned while it streams and after a removal from another process', async () => {
    const directory = await appData(),
      [uploader, remover, collector] = await Promise.all([launch(directory), launch(directory), launch(directory)]),
      key = 'composer:project-a:held';
    const upload = uploader.event({ op: 'put', key, size: 1024, held: true });
    await upload.event;
    // While the body streams, the key is already durably owned by the uploader.
    const during = await survey(collector);
    expect(during.ok).toBe(true);
    expect((await remover.send({ op: 'delete', key })).status).toBe(204);
    await uploader.send({ op: 'release', key });
    expect((await upload.done).status).toBe(204);
    // Publication after the other removal leaves a record its publisher still owns.
    expect(await remover.send({ op: 'get', key })).toMatchObject({ status: 200, size: 1024 });
    const after = await survey(collector);
    expect(after.plan?.referenced).toEqual([key]);
    expect(after.plan?.putMarks).toEqual([]);
  });

  it('protects a window whose bridge died while its shell lives, and releases it when both are gone', async () => {
    const directory = await appData(),
      host = await launch(directory, 'host'),
      collector = await launch(directory),
      key = 'composer:project-a:orphan';
    expect((await host.send({ op: 'put', key, size: 2048 })).status).toBe(204);
    // A dead bridge with a live shell (a relaunch in progress) is never presumed gone.
    process.kill(host.pid, 'SIGKILL');
    await exited(host.pid);
    expect((await survey(collector)).plan).toMatchObject({ referenced: [key], putMarks: [], deleteHolders: [] });
    // With the shell gone too, the owner is proven gone and the unreferenced record is marked.
    process.kill(host.ppid, 'SIGKILL');
    await exited(host.ppid);
    const released = await survey(collector);
    expect(released.plan?.deleteHolders).toHaveLength(1);
    expect(released.plan?.putMarks).toEqual([expect.objectContaining({ key })]);
    expect(released.plan?.deleteFiles).toEqual([]);
    // A relaunched bridge still reads the record, and owning it again keeps it.
    const relaunched = await launch(directory);
    expect(await relaunched.send({ op: 'get', key })).toMatchObject({ status: 200, size: 2048 });
    expect((await survey(collector)).plan?.referenced).toEqual([key]);
  });

  it('keeps a key another live window holds when a valid session snapshot omits it', async () => {
    const directory = await appData(),
      [windowA, windowB] = await Promise.all([launch(directory), launch(directory)]),
      key = 'composer:project-a:live';
    expect((await windowA.send({ op: 'put', key, size: 16 })).status).toBe(204);
    expect(
      (await windowB.send({ op: 'pref', key: 'hotsheet.workspace.project-session.v1.project-a', value: session([]) }))
        .status,
    ).toBe(204);
    expect((await survey(windowB)).plan).toMatchObject({ referenced: [key], putMarks: [] });
  });

  it('recovers from a process killed inside its transaction and blocks on its interrupted save', async () => {
    const directory = await appData(),
      crashing = await launch(directory),
      key = 'composer:project-a:partial';
    expect((await crashing.send({ op: 'put', key, size: 4 })).status).toBe(204);
    void crashing.send({ op: 'crash-in-transaction' });
    await exited(crashing.pid);
    // SQLite rolled the uncommitted owner back; the next process proceeds.
    const next = await launch(directory);
    const clean = await survey(next);
    expect(clean.ok).toBe(true);
    expect(clean.plan?.referenced).toEqual([key]);
    // A save killed between its temporary and its rename blocks collection.
    const writer = await launch(directory);
    void writer.send({ op: 'crash-temp', key });
    await exited(writer.pid);
    const blocked = await survey(next);
    expect(blocked).toMatchObject({ ok: false, reason: 'an interrupted save was found' });
    expect(blocked.interrupted).toHaveLength(1);
    expect(
      (await readdir(join(directory, DESKTOP_DRAFT_FILES_DIRECTORY))).filter((name) =>
        name.startsWith(desktopRecordName(key)),
      ),
    ).toHaveLength(2);
  });
});

describe('desktop draft collection across bridge processes (HS2-RR4PMF)', () => {
  it('sweeps only what a closed app left unreferenced while live bridges upload and hold keys', async () => {
    const directory = await appData(),
      closed = await launch(directory, 'host'),
      orphan = 'composer:project-a:left-behind',
      referenced = 'composer:project-a:in-session',
      held = 'not-working:project-b:held',
      streaming = 'composer:project-c:streaming';
    // A closed app staged two files; its session names only one of them.
    expect((await closed.send({ op: 'put', key: orphan, size: 4096 })).status).toBe(204);
    expect((await closed.send({ op: 'put', key: referenced, size: 64 })).status).toBe(204);
    expect(
      (
        await closed.send({
          op: 'pref',
          key: 'hotsheet.workspace.project-session.v1.project-a',
          value: session(['in-session']),
        })
      ).status,
    ).toBe(204);
    process.kill(closed.pid, 'SIGKILL');
    process.kill(closed.ppid, 'SIGKILL');
    await Promise.all([exited(closed.pid), exited(closed.ppid)]);
    const [window, collector] = await Promise.all([launch(directory), launch(directory, 'bridge', 0)]);
    expect((await window.send({ op: 'put', key: held, size: 32 })).status).toBe(204);
    const upload = window.event({ op: 'put', key: streaming, size: 512, held: true });
    await upload.event;
    expect((await collector.send({ op: 'collect' })).result).toMatchObject({
      status: 'collected',
      marked: [orphan],
      deleted: [],
      removedOwners: 1,
    });
    // The second proof deletes the left-behind record while the upload is still streaming.
    expect((await collector.send({ op: 'collect' })).result).toMatchObject({ deleted: [orphan], marked: [] });
    await window.send({ op: 'release', key: streaming });
    expect((await upload.done).status).toBe(204);
    for (const key of [referenced, held, streaming])
      expect((await window.send({ op: 'get', key })).status, key).toBe(200);
    expect((await window.send({ op: 'get', key: orphan })).status).toBe(404);
    // Nothing else becomes collectable afterwards.
    expect((await collector.send({ op: 'collect' })).result).toMatchObject({ deleted: [], marked: [] });
  });
});

describe('an older desktop build running beside a newer one (HS2-ZK9RAG)', () => {
  it('never collects what a pre-ownership build stages or holds, while newer orphans still go', async () => {
    const directory = await appData(),
      closed = await launch(directory, 'host'),
      older = await launch(directory, 'legacy'),
      staged = 'composer:project-a:older-staged',
      uploading = 'composer:project-a:older-uploading',
      orphan = 'composer:project-a:newer-orphan',
      kept = 'not-working:project-b:newer-held';
    // A newer app staged a file and quit without a session naming it.
    expect((await closed.send({ op: 'put', key: orphan, size: 256 })).status).toBe(204);
    process.kill(closed.pid, 'SIGKILL');
    process.kill(closed.ppid, 'SIGKILL');
    await Promise.all([exited(closed.pid), exited(closed.ppid)]);
    // The older build stages one file and is midway through saving another. Neither is owned in
    // the index, and a newer window's session snapshot for the same project names neither.
    expect((await older.send({ op: 'put', key: staged, size: 4096 })).status).toBe(204);
    const held = older.event({ op: 'put', key: uploading, size: 64, held: true });
    await held.event;
    const [window, collector] = await Promise.all([launch(directory), launch(directory, 'bridge', 0)]);
    expect((await window.send({ op: 'put', key: kept, size: 32 })).status).toBe(204);
    expect(
      (await window.send({ op: 'pref', key: 'hotsheet.workspace.project-session.v1.project-a', value: session([]) }))
        .status,
    ).toBe(204);
    // Its unnamed temporary does not block the sweep, which never looks at the older build's files.
    expect((await collector.send({ op: 'collect' })).result).toMatchObject({
      status: 'collected',
      marked: [orphan],
      deleted: [],
    });
    expect((await collector.send({ op: 'collect' })).result).toMatchObject({ deleted: [orphan], marked: [] });
    await older.send({ op: 'release', key: uploading });
    expect((await held.done).status).toBe(204);
    expect((await collector.send({ op: 'collect' })).result).toMatchObject({ deleted: [], marked: [] });
    // Everything the older build holds is intact, and it cannot see a newer build's record at all.
    expect(await older.send({ op: 'get', key: staged })).toMatchObject({ status: 200, size: 4096 });
    expect(await older.send({ op: 'get', key: uploading })).toMatchObject({ status: 200, size: 64 });
    expect((await older.send({ op: 'get', key: kept })).status).toBe(404);
    // A newer window still restores the older build's record, and removing it clears it there too.
    expect(await window.send({ op: 'get', key: staged })).toMatchObject({ status: 200, size: 4096 });
    expect((await window.send({ op: 'delete', key: staged })).status).toBe(204);
    expect((await older.send({ op: 'get', key: staged })).status).toBe(404);
    expect((await window.send({ op: 'get', key: kept })).status).toBe(200);
  });

  it("keeps an idle older window's staged record through repeated sweeps past the delay", async () => {
    const directory = await appData(),
      older = await launch(directory, 'legacy'),
      collector = await launch(directory, 'bridge', 0),
      key = 'composer:project-a:older-idle';
    expect((await older.send({ op: 'put', key, size: 128 })).status).toBe(204);
    expect(
      (await older.send({ op: 'pref', key: 'hotsheet.workspace.project-session.v1.project-a', value: session([]) }))
        .status,
    ).toBe(204);
    for (let run = 0; run < 3; run += 1)
      expect((await collector.send({ op: 'collect' })).result).toMatchObject({
        status: 'collected',
        deleted: [],
        marked: [],
      });
    expect(await older.send({ op: 'get', key })).toMatchObject({ status: 200, size: 128 });
  });
});
