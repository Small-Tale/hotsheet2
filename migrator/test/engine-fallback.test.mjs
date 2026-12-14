// HS2-D0V2NB: the pglite-migrate engine download is reserved for a datadir stamped with
// another Postgres major. The bundled PGLite throws the same initialization error for a
// damaged datadir, so a damaged PG17 copy must fail with guidance and never fetch.
// All clusters here are synthetic, written by the bundled engine in a temp directory.
import { describe, it, expect, beforeAll, afterAll, vi } from 'vitest';
import { PGlite } from '@electric-sql/pglite';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import * as nodeFs from 'node:fs';
import { tmpdir } from 'node:os';
import * as nodePath from 'node:path';
import { basename, join } from 'node:path';

// HS2-TDKTY7: Vitest can start the next case while a timed-out export is still running.
// The export copy carries its fixture marker, so a late probe can only reach its own spy.
const ENGINE_CASE_MARKER = '.hs2-engine-test-case';
const openDataDirByCase = new Map();
vi.mock('pglite-migrate', () => ({
  openDataDir(work, ...args) {
    const owner = readFileSync(join(work, ENGINE_CASE_MARKER), 'utf8');
    const open = openDataDirByCase.get(owner);
    if (!open) throw new Error('No pglite-migrate fixture owns this datadir copy');
    return open(work, ...args);
  },
}));

const { BUNDLED_PG_MAJOR, copyDatabase, exportDatadir, isBundledInitFailure, readDatadirMajor, shouldFetchEngine } =
  await import('../src/export.mjs');

// The bundled engine's measured failures (PGLite 0.4.6): one message for a datadir of
// another major and for a damaged one, and a WASM abort when files are missing.
const INIT_FAILURE = new Error('PGlite failed to initialize properly');
const WASM_ABORT = Object.assign(new Error('Aborted(). Build with -sASSERTIONS for more info.'), {
  name: 'RuntimeError',
});

describe('engine fallback classification (HS2-D0V2NB)', () => {
  it('pins the bundled major to the installed engine', async () => {
    const db = new PGlite();
    try {
      const { rows } = await db.query(`select current_setting('server_version') as v`);
      expect(Number.parseInt(rows[0].v, 10)).toBe(BUNDLED_PG_MAJOR);
    } finally {
      await db.close();
    }
  });

  it('recognizes only the bundled engine initialization signatures', () => {
    expect(isBundledInitFailure(INIT_FAILURE)).toBe(true);
    expect(isBundledInitFailure(WASM_ABORT)).toBe(true);
    for (const unrelated of [
      new Error('could not read file "base/5/1259": wasm memory access out of bounds'),
      new Error('Aborted() by a plain Error, not the WASM runtime'),
      new Error('EngineMismatchError: engine major 18'),
      new Error('relation "tickets" does not exist'),
      Object.assign(new Error('unreachable'), { name: 'RuntimeError' }),
      new Error(''),
      null,
      undefined,
      'PGlite failed to initialize properly',
    ]) {
      expect(isBundledInitFailure(unrelated)).toBe(false);
    }
  });

  it.each([
    ['newer major', INIT_FAILURE, 18, true],
    ['older major', INIT_FAILURE, 16, true],
    ['newer major, WASM abort', WASM_ABORT, 18, true],
    ['bundled major (damaged)', INIT_FAILURE, BUNDLED_PG_MAJOR, false],
    ['bundled major, WASM abort (damaged)', WASM_ABORT, BUNDLED_PG_MAJOR, false],
    ['unreadable PG_VERSION', INIT_FAILURE, null, false],
    ['unrelated error on another major', new Error('disk I/O error'), 18, false],
  ])('%s -> fetch %s', (_name, err, major, expected) => {
    expect(shouldFetchEngine(err, major)).toBe(expected);
  });

  it('reads the PG_VERSION major and rejects absent or malformed stamps', () => {
    const dir = mkdtempSync(join(tmpdir(), 'hs2-pgversion-'));
    try {
      expect(readDatadirMajor(nodeFs, nodePath, dir)).toBeNull();
      for (const [raw, major] of [
        ['17\n', 17],
        [' 18 ', 18],
        ['xx\n', null],
        ['', null],
        ['17.2', null],
        ['0', null],
        ['-1', null],
      ]) {
        writeFileSync(join(dir, 'PG_VERSION'), raw);
        expect(readDatadirMajor(nodeFs, nodePath, dir)).toBe(major);
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('exportDatadir engine selection (HS2-D0V2NB)', () => {
  let seed;
  const scratch = [];

  beforeAll(async () => {
    seed = mkdtempSync(join(tmpdir(), 'hs2-engine-seed-'));
    const db = new PGlite(join(seed, 'db'));
    await db.exec(`create table tickets (id serial primary key, ticket_number text, title text not null);
      insert into tickets (ticket_number, title) values ('HS-1', 'synthetic');`);
    await db.close();
  });
  afterAll(() => {
    openDataDirByCase.clear();
    for (const dir of [seed, ...scratch]) rmSync(dir, { recursive: true, force: true });
  });

  /** A copied and optionally damaged cluster with its own engine mock. */
  function variant(mutate) {
    const hs = mkdtempSync(join(tmpdir(), 'hs2-engine-case-'));
    scratch.push(hs);
    cpSync(seed, hs, { recursive: true });
    const db = join(hs, 'db');
    const owner = basename(hs);
    const openDataDir = vi.fn();
    writeFileSync(join(db, ENGINE_CASE_MARKER), owner);
    openDataDirByCase.set(owner, openDataDir);
    mutate(db);
    return { hs, openDataDir };
  }

  it('opens a healthy bundled-major datadir without touching pglite-migrate', async () => {
    const { hs, openDataDir } = variant(() => {});
    const out = await exportDatadir(hs, null);
    expect(out.tickets.map((t) => t.ticket_number)).toEqual(['HS-1']);
    expect(openDataDir).not.toHaveBeenCalled();
  });

  it.each([
    ['a garbage pg_control', (db) => writeFileSync(join(db, 'global', 'pg_control'), Buffer.alloc(8192, 7))],
    ['a missing pg_control (WASM abort)', (db) => rmSync(join(db, 'global', 'pg_control'))],
    ['a missing base directory', (db) => rmSync(join(db, 'base'), { recursive: true })],
    ['an unparseable PG_VERSION', (db) => writeFileSync(join(db, 'PG_VERSION'), 'xx\n')],
  ])(
    'fails a damaged datadir with %s and never fetches an engine',
    async (_name, mutate) => {
      const { hs, openDataDir } = variant(mutate);
      await expect(exportDatadir(hs, null)).rejects.toThrow(/looks damaged.*No engine was downloaded/s);
      expect(openDataDir).not.toHaveBeenCalled();
    },
    30000,
  );

  it('hands a datadir stamped with another major to pglite-migrate', async () => {
    const { hs, openDataDir } = variant((db) => writeFileSync(join(db, 'PG_VERSION'), '18\n'));
    const fetched = new PGlite();
    await fetched.exec(`create table tickets (id serial primary key, ticket_number text, title text not null);
      insert into tickets (ticket_number, title) values ('HS-7', 'from fetched engine');`);
    openDataDir.mockResolvedValueOnce(fetched);
    const out = await exportDatadir(hs, null);
    expect(out.tickets.map((t) => t.ticket_number)).toEqual(['HS-7']);
    expect(openDataDir).toHaveBeenCalledTimes(1);
    expect(openDataDir.mock.calls[0][2]).toMatchObject({
      fetchMissingEngine: true,
      pgliteOptions: { database: 'postgres' },
    });
  });

  it('keeps every pglite-migrate cause when the fetched engine cannot open either database', async () => {
    const { hs, openDataDir } = variant((db) => writeFileSync(join(db, 'PG_VERSION'), '18\n'));
    openDataDir
      .mockRejectedValueOnce(new Error('postgres refused'))
      .mockRejectedValueOnce(new Error('template1 refused'));
    await expect(exportDatadir(hs, null)).rejects.toThrow(
      'See docs/07 / HS2-1V0XZB. Causes: postgres: postgres refused; template1: template1 refused.',
    );
    expect(openDataDir).toHaveBeenCalledTimes(2);
  });

  it('keeps late fallback probes on the originating datadir copy (HS2-TDKTY7)', async () => {
    const { openDataDir } = await import('pglite-migrate');
    const [first, next] = Array.from({ length: 2 }, () => {
      const fixture = variant(() => {});
      const work = mkdtempSync(join(tmpdir(), 'hs2-engine-export-copy-'));
      scratch.push(work);
      copyDatabase(nodeFs, nodePath, join(fixture.hs, 'db'), work);
      return { work, open: fixture.openDataDir };
    });

    first.open.mockResolvedValueOnce('first fixture');
    const { promise, resolve } = Promise.withResolvers();
    const late = promise.then(() => openDataDir(first.work));
    next.open
      .mockRejectedValueOnce(new Error('postgres refused'))
      .mockRejectedValueOnce(new Error('template1 refused'));
    resolve();

    await expect(late).resolves.toBe('first fixture');
    expect(next.open).not.toHaveBeenCalled();
    await expect(openDataDir(next.work)).rejects.toThrow('postgres refused');
    await expect(openDataDir(next.work)).rejects.toThrow('template1 refused');
    expect(first.open).toHaveBeenCalledExactlyOnceWith(first.work);
  });
});
