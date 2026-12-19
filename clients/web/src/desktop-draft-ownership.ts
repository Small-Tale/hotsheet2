import { createHash, randomUUID } from 'node:crypto';
import { chmod, mkdir, open, readdir, readFile, rm, stat } from 'node:fs/promises';
import { join } from 'node:path';
import type { DatabaseSync } from 'node:sqlite';

import { parseDesktopDraftFileMetadata, parseDesktopStorageEntry } from './desktop-storage-contract';
import {
  DRAFT_HOLDER_SCHEMA,
  DRAFT_HOLDER_VERSION,
  type DraftCollectionPlan,
  type DraftCollectionResult,
  type DraftHolderRecord,
  draftReferenceCensusOf,
  parseDraftHolder,
  planDraftFileCollection,
  type SavedPreference,
} from './draft-file-collection';
import { parseJson } from './json-value';

/**
 * Durable desktop draft-file ownership (HS2-K17CD0), the native adapter of the shared collection
 * lifecycle in `draft-file-collection.ts`.
 *
 * Every desktop bridge process sharing one app-data directory coordinates through
 * `draft-files-v1/ownership-v1.sqlite`; the records it governs live in `draft-files-v2`. Its
 * write transaction (`BEGIN IMMEDIATE`) is the cross-process exclusion: the operating system
 * releases it when a process dies, so no stale lock is ever guessed at. Inside it a bridge records the keys it owns (`holders`), and a collection
 * reads owners, marks, the saved-session census and the record files together.
 *
 * A bridge owns a key before any of its bytes exist or are read: a save registers on arrival and
 * again when it publishes, a load registers before reading, and a removal unregisters only after
 * the record is gone. An owner lives in its bridge process and the desktop shell that launched it
 * (`process.ppid`); it is gone only when neither process exists, so a window that outlives a
 * relaunched bridge stays protected. Liveness is never inferred from time.
 */

/**
 * Draft bytes live beside the preference records; the preference listing ignores directories.
 * Ownership-aware builds write records here, and only here are records ever collected
 * (HS2-ZK9RAG): a pre-ownership build never reads or writes this directory, so no record in it can
 * be one an older build running at the same time holds without registering.
 */
export const DESKTOP_DRAFT_FILES_DIRECTORY = 'draft-files-v2';
/**
 * Records written by pre-ownership builds (HS2-791W19) and the shared ownership index. Restores
 * still read a record here and removals still clear one, but no collection ever lists or deletes
 * it: an older build running beside this one may hold any of its keys without registering them.
 */
export const DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY = 'draft-files-v1';
export const DESKTOP_DRAFT_OWNERSHIP_FILE = 'ownership-v1.sqlite';
export const DESKTOP_DRAFT_OWNERSHIP_SCHEMA = 'hotsheet-desktop-draft-ownership';
export const DESKTOP_DRAFT_OWNERSHIP_VERSION = 1;
/** How long a request waits for another process's transaction before it fails. */
export const DESKTOP_DRAFT_LOCK_WAIT_MS = 30_000;
/** A draft record's metadata is a few hundred bytes; anything larger is not one of ours. */
const METADATA_LIMIT = 64 * 1024;

/** The private record name for a draft or preference key. */
export function desktopRecordName(key: string): string {
  return createHash('sha256').update(key).digest('hex');
}

/** A temporary for an atomic write names its writer, so a survivor proves an interrupted save. */
export function desktopTemporaryName(name: string, pid = process.pid): string {
  return `${name}.${String(pid)}.${randomUUID()}.tmp`;
}

/** The writer of a temporary, or `undefined` for one that does not name it (an older build). */
export function desktopTemporaryWriter(name: string): number | undefined {
  const match = /^[a-f0-9]{64}\.([1-9][0-9]{0,9})\.[0-9a-f-]{36}\.tmp$/.exec(name);
  return match ? Number(match[1]) : undefined;
}

/** `false` only when no process has `pid`; pid reuse or a denied probe keeps it alive. */
export function processMayRun(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return !(error instanceof Error && 'code' in error && error.code === 'ESRCH');
  }
}

/** The ownership index is missing a table, of another version, or unreadable. */
export class DraftOwnershipUnusable extends Error {}

export type DesktopDraftSurvey =
  | { ok: true; plan: Extract<DraftCollectionPlan, { ok: true }>; records: ReadonlyMap<string, string> }
  | { ok: false; reason: string; interrupted: string[] };

export interface DesktopDraftOwnershipOptions {
  /** The processes this owner lives in; default this bridge and the shell that launched it. */
  pids?: number[];
  processMayRun?: (pid: number) => boolean;
  now?: () => number;
  sweepDelayMs?: number;
  lockWaitMs?: number;
  /** Called each time another process holds the transaction this bridge waits for (diagnostics). */
  onBusy?: () => void;
}

function errorCode(error: unknown): unknown {
  return error instanceof Error && 'code' in error ? error.code : undefined;
}

/** SQLite's `SQLITE_BUSY`: another connection holds the write transaction. */
function busy(error: unknown): boolean {
  return error instanceof Error && 'errcode' in error && error.errcode === 5;
}

export function createDesktopDraftOwnership(preferences: string, options: DesktopDraftOwnershipOptions = {}) {
  const drafts = join(preferences, DESKTOP_DRAFT_FILES_DIRECTORY),
    // The index stays where the first ownership-aware builds put it, so every one of them shares
    // the same lock and owners, whichever directory its records are in.
    index = join(preferences, DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY),
    pids = [...new Set(options.pids ?? [process.pid, process.ppid])].filter((pid) => pid > 0),
    alive = options.processMayRun ?? processMayRun,
    now = options.now ?? Date.now,
    lockWaitMs = options.lockWaitMs ?? DESKTOP_DRAFT_LOCK_WAIT_MS,
    id = randomUUID(),
    // Keys this bridge registered: a superset of what its windows hold, dropped only by a removal.
    held = new Set<string>();
  let database: Promise<DatabaseSync> | undefined,
    queue: Promise<unknown> = Promise.resolve();

  async function openDatabase(): Promise<DatabaseSync> {
    await mkdir(index, { recursive: true, mode: 0o700 });
    // Loaded on first use: only a desktop bridge needs it, and it reports itself experimental.
    const { DatabaseSync } = await import('node:sqlite'),
      path = join(index, DESKTOP_DRAFT_OWNERSHIP_FILE),
      opened = new DatabaseSync(path);
    // Never block the event loop waiting: `begin` retries with a bounded backoff instead.
    opened.exec('PRAGMA busy_timeout = 0');
    await chmod(path, 0o600).catch(() => undefined);
    return opened;
  }
  function connection(): Promise<DatabaseSync> {
    database ??= openDatabase().catch((error: unknown) => {
      database = undefined;
      throw new DraftOwnershipUnusable(`The draft ownership index cannot be opened (${String(errorCode(error))}).`, {
        cause: error,
      });
    });
    return database;
  }
  /**
   * Run `statement` until no other connection holds the lock it needs. `BEGIN IMMEDIATE` waits
   * for another process's transaction; `COMMIT` can briefly meet a contender's read lock, and a
   * busy `COMMIT` leaves the transaction open to retry.
   */
  async function until(db: DatabaseSync, statement: 'BEGIN IMMEDIATE' | 'COMMIT') {
    const deadline = Date.now() + lockWaitMs;
    for (let attempt = 0; ; attempt += 1) {
      try {
        db.exec(statement);
        return;
      } catch (error) {
        if (!busy(error)) {
          if (statement === 'COMMIT') throw error;
          throw new DraftOwnershipUnusable('The draft ownership index cannot be locked.', { cause: error });
        }
        if (Date.now() >= deadline)
          throw new Error('Another Hot Sheet window is still updating draft files.', { cause: error });
        options.onBusy?.();
      }
      await new Promise((resolve) => setTimeout(resolve, Math.min(100, 2 ** attempt)));
    }
  }
  /** Create the index in an empty database, or refuse one this build does not understand. */
  function ensureSchema(db: DatabaseSync) {
    const tables = new Set(
      db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .all()
        .map((row) => row.name),
    );
    if (!tables.size) {
      db.exec(
        'CREATE TABLE meta (name TEXT PRIMARY KEY, value TEXT NOT NULL);' +
          'CREATE TABLE holders (id TEXT PRIMARY KEY, record TEXT NOT NULL);' +
          'CREATE TABLE marks (key TEXT PRIMARY KEY, record TEXT NOT NULL);',
      );
      const insert = db.prepare('INSERT INTO meta (name, value) VALUES (?, ?)');
      insert.run('schema', DESKTOP_DRAFT_OWNERSHIP_SCHEMA);
      insert.run('version', String(DESKTOP_DRAFT_OWNERSHIP_VERSION));
      return;
    }
    if (!['meta', 'holders', 'marks'].every((table) => tables.has(table)))
      throw new DraftOwnershipUnusable('The draft ownership index has an unknown shape.');
    const meta = new Map(
      db
        .prepare('SELECT name, value FROM meta')
        .all()
        .map((row) => [row.name, row.value]),
    );
    if (
      meta.get('schema') !== DESKTOP_DRAFT_OWNERSHIP_SCHEMA ||
      meta.get('version') !== String(DESKTOP_DRAFT_OWNERSHIP_VERSION)
    )
      throw new DraftOwnershipUnusable('The draft ownership index is of an unknown version.');
  }
  /**
   * Run `work` inside the cross-process transaction, one at a time in this bridge. A failure
   * rolls back every index change it made; file changes are made last, just before the commit.
   */
  function exclusive<T>(work: (db: DatabaseSync) => Promise<T> | T): Promise<T> {
    const run = queue
      .catch(() => undefined)
      .then(async () => {
        const db = await connection();
        await until(db, 'BEGIN IMMEDIATE');
        try {
          try {
            ensureSchema(db);
          } catch (error) {
            throw error instanceof DraftOwnershipUnusable
              ? error
              : new DraftOwnershipUnusable('The draft ownership index cannot be read.', { cause: error });
          }
          const result = await work(db);
          await until(db, 'COMMIT');
          return result;
        } catch (error) {
          try {
            db.exec('ROLLBACK');
          } catch {
            // SQLite already rolled back after an I/O error.
          }
          throw error;
        }
      });
    queue = run;
    return run;
  }
  function holderRecord(): DraftHolderRecord {
    return { schema: DRAFT_HOLDER_SCHEMA, version: DRAFT_HOLDER_VERSION, id, proof: 'process', pids, keys: [...held] };
  }
  /** Record this owner's whole key set, which also restores it after an index was recreated. */
  function record(db: DatabaseSync, keys: readonly string[]) {
    db.prepare('INSERT OR REPLACE INTO holders (id, record) VALUES (?, ?)').run(id, JSON.stringify(holderRecord()));
    const unmark = db.prepare('DELETE FROM marks WHERE key = ?');
    for (const key of keys) unmark.run(key);
  }
  function own(db: DatabaseSync, keys: readonly string[]) {
    for (const key of keys) held.add(key);
    record(db, keys);
  }

  /** Read every input of a collection inside the transaction and plan it; changes nothing. */
  async function survey(db: DatabaseSync): Promise<DesktopDraftSurvey> {
    const interrupted: string[] = [];
    let blocked: string | undefined;
    const temporary = (directory: string, name: string) => {
      const writer = desktopTemporaryWriter(name);
      // Every current writer commits inside this transaction, so a temporary is never in flight
      // here unless an older build wrote it.
      if (writer === undefined || alive(writer)) blocked ??= 'a draft or session save is still in progress';
      else interrupted.push(join(directory, name));
    };
    const list = async (directory: string) => {
      try {
        return await readdir(directory);
      } catch (error) {
        if (errorCode(error) === 'ENOENT') return [];
        throw error;
      }
    };
    const saved: SavedPreference[] = [];
    for (const name of await list(preferences)) {
      if (name.endsWith('.tmp')) {
        temporary(preferences, name);
        continue;
      }
      if (!/^[a-f0-9]{64}\.json$/.test(name)) continue;
      let entry;
      try {
        entry = parseDesktopStorageEntry(parseJson(await readFile(join(preferences, name), 'utf8')));
      } catch (error) {
        if (errorCode(error) !== undefined) throw error;
        return { ok: false, reason: 'a saved preference is malformed', interrupted };
      }
      if (`${desktopRecordName(entry.key)}.json` !== name)
        return { ok: false, reason: 'a saved preference is filed under another key', interrupted };
      saved.push(entry);
    }
    const records = new Map<string, string>(),
      fileKeys: string[] = [];
    for (const name of await list(drafts)) {
      if (name.endsWith('.tmp')) {
        temporary(drafts, name);
        continue;
      }
      if (!/^[a-f0-9]{64}\.draft$/.test(name)) continue;
      const key = await draftRecordKey(join(drafts, name));
      // An unreadable or misfiled record is kept: the planner never collects an unknown key.
      const known = key !== undefined && `${desktopRecordName(key)}.draft` === name;
      fileKeys.push(known ? key : `unreadable:${name}`);
      if (known) records.set(key, name);
    }
    if (blocked) return { ok: false, reason: blocked, interrupted: [] };
    if (interrupted.length) return { ok: false, reason: 'an interrupted save was found', interrupted };
    const holders = db.prepare('SELECT id, record FROM holders').all(),
      marks = db.prepare('SELECT key, record FROM marks').all(),
      parse = (text: unknown) => {
        try {
          return typeof text === 'string' ? parseJson(text) : undefined;
        } catch {
          return undefined;
        }
      };
    const owners = holders.map((row) => ({ key: row.id, value: parse(row.record) })),
      live = new Set<string>();
    for (const owner of owners) {
      const holder = parseDraftHolder(owner.value);
      if (holder?.proof === 'process' && holder.pids?.some((pid) => alive(pid))) live.add(holder.id);
    }
    const plan = planDraftFileCollection({
      fileKeys,
      holders: owners,
      marks: marks.map((row) => ({ key: row.key, value: parse(row.record) })),
      holdersBeforeQuery: new Set(owners.flatMap((owner) => (typeof owner.key === 'string' ? [owner.key] : []))),
      liveHolders: live,
      census: draftReferenceCensusOf(saved),
      now: now(),
      sweepDelayMs: options.sweepDelayMs,
      holderProof: 'process',
    });
    return plan.ok ? { ok: true, plan, records } : { ok: false, reason: plan.reason, interrupted: [] };
  }

  return {
    /** This bridge's owner id (tests and diagnostics). */
    id,
    exclusive,
    /** Own `keys` durably before their bytes are written or read. */
    hold(keys: readonly string[]): Promise<void> {
      return exclusive((db) => {
        own(db, keys);
      });
    },
    /** Own `key` and publish its bytes in one transaction, so no collection sees them unowned. */
    publish(key: string, write: () => Promise<void>): Promise<void> {
      return exclusive(async (db) => {
        own(db, [key]);
        await write();
      });
    },
    /** Remove `key`'s bytes, then stop owning it, in one transaction. */
    discard(key: string, remove: () => Promise<void>): Promise<void> {
      return exclusive(async (db) => {
        await remove();
        held.delete(key);
        record(db, [key]);
      });
    },
    /**
     * Plan a collection without applying it: what would be marked, deleted and kept, or why the
     * collection must not run. There is deliberately no way to supply a live set.
     */
    inspect(): Promise<DesktopDraftSurvey> {
      return exclusive((db) => survey(db));
    },
    survey,
    /**
     * Collect once (HS2-RR4PMF): apply the survey's plan in the same transaction, or report why
     * nothing was collected. A dead writer's temporary can never be committed, so an aborted run
     * clears it and a later run can proceed.
     */
    collect(): Promise<DraftCollectionResult> {
      return exclusive(async (db) => {
        const surveyed = await survey(db);
        if (!surveyed.ok) {
          for (const path of surveyed.interrupted) await rm(path, { force: true });
          return { status: 'aborted', reason: surveyed.reason };
        }
        const { plan, records } = surveyed,
          putMark = db.prepare('INSERT OR REPLACE INTO marks (key, record) VALUES (?, ?)'),
          dropMark = db.prepare('DELETE FROM marks WHERE key = ?'),
          dropHolder = db.prepare('DELETE FROM holders WHERE id = ?');
        for (const mark of plan.putMarks) putMark.run(mark.key, JSON.stringify(mark.value));
        for (const key of plan.deleteMarks) dropMark.run(key);
        for (const holder of plan.deleteHolders) dropHolder.run(holder);
        // Records go last: a failed removal rolls the index back, and the mark of a record that
        // did go is dropped by the next run.
        for (const key of plan.deleteFiles) {
          const name = records.get(key);
          if (name) await rm(join(drafts, name), { force: true });
        }
        return {
          status: 'collected',
          deleted: plan.deleteFiles,
          marked: plan.putMarks.map((mark) => mark.key),
          kept: plan.referenced.length + plan.unknown.length,
          removedOwners: plan.deleteHolders.length,
        };
      });
    },
    async close(): Promise<void> {
      await queue.catch(() => undefined);
      const db = database;
      database = undefined;
      (await db?.catch(() => undefined))?.close();
    },
  };
}

export type DesktopDraftOwnership = ReturnType<typeof createDesktopDraftOwnership>;

/** The key a committed draft record names, or `undefined` when its header cannot be trusted. */
async function draftRecordKey(path: string): Promise<string | undefined> {
  const handle = await open(path, 'r');
  try {
    const length = Buffer.alloc(4);
    if ((await handle.read(length, 0, 4, 0)).bytesRead < 4) return undefined;
    const size = length.readUInt32BE(0);
    if (size > METADATA_LIMIT) return undefined;
    const header = Buffer.alloc(size);
    if ((await handle.read(header, 0, size, 4)).bytesRead < size) return undefined;
    try {
      return parseDesktopDraftFileMetadata(parseJson(header.toString('utf8'))).key;
    } catch {
      return undefined;
    }
  } finally {
    await handle.close();
  }
}

/**
 * The headless collection (HS2-RR4PMF): `local-host --collect-desktop-draft-files <directory>`
 * runs the same transaction a desktop page load triggers, against an explicitly named app-data
 * preference directory, and prints the result as JSON. It never accepts a live set; owners and
 * references come only from that directory.
 */
export async function collectDesktopDraftFilesCommand(
  directory: string | undefined,
): Promise<{ code: number; output: string }> {
  if (!directory?.trim())
    return { code: 2, output: 'Usage: local-host --collect-desktop-draft-files <desktop preference directory>' };
  try {
    if (!(await stat(directory)).isDirectory()) throw new Error('not a directory');
  } catch {
    return { code: 2, output: 'The desktop preference directory does not exist.' };
  }
  const ownership = createDesktopDraftOwnership(directory, { pids: [process.pid] });
  try {
    const result = await ownership.collect();
    return { code: result.status === 'aborted' ? 1 : 0, output: JSON.stringify(result) };
  } catch (error) {
    const reason = error instanceof DraftOwnershipUnusable ? error.message : 'Draft collection failed.';
    return { code: 1, output: JSON.stringify({ status: 'aborted', reason }) };
  } finally {
    await ownership.close();
  }
}
