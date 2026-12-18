import { browserRandomId } from './browser-id';
import {
  DRAFT_HOLDER_SCHEMA,
  DRAFT_HOLDER_VERSION,
  type DraftHolderRecord,
  draftReferenceCensus,
  planDraftFileCollection,
} from './draft-file-collection';

/**
 * Browser IndexedDB draft-file ownership and orphan collection (HS2-9J99CX).
 *
 * Version 2 of the origin's draft database adds `holders` (one record per live tab, guarded by
 * that tab's Web Lock) and `marks` (unreferenced records waiting to be re-proved) beside the
 * unchanged `files` records. Already-open builds that request version 1 can no longer open it,
 * so they cannot write records nobody owns. Every save, read and removal changes the bytes, this
 * tab's owner keys and the record's mark in one transaction. `collect` applies the shared
 * lifecycle in `draft-file-collection.ts` inside one transaction with the saved-session census.
 */

export const DRAFT_DATABASE = 'hotsheet-draft-files-v1';
export const DRAFT_DATABASE_VERSION = 2;
export const FILES_STORE = 'files';
export const HOLDERS_STORE = 'holders';
export const MARKS_STORE = 'marks';
export const HOLDER_LOCK_PREFIX = 'hotsheet-draft-holder:';
export const COLLECTOR_LOCK = 'hotsheet-draft-files-collector';

type DraftLocks = Pick<LockManager, 'request'> & Partial<Pick<LockManager, 'query'>>;

export interface BrowserDraftStoreOptions {
  indexedDB?: () => IDBFactory;
  /** `null` means this context has no Web Locks: no owner registers and nothing is collected. */
  locks?: () => DraftLocks | null;
  storage?: () => Pick<Storage, 'length' | 'key' | 'getItem'>;
  randomId?: () => string;
  now?: () => number;
  sweepDelayMs?: number;
}

export type DraftCollectionResult =
  | { status: 'collected'; deleted: string[]; marked: string[]; kept: number; removedOwners: number }
  | { status: 'skipped'; reason: string }
  | { status: 'aborted'; reason: string };

interface Owner {
  id: string;
  proof: DraftHolderRecord['proof'];
  release: () => void;
}

function defaultLocks(): DraftLocks | null {
  const locks = typeof navigator === 'undefined' ? undefined : (navigator as Partial<Navigator>).locks;
  return locks && typeof locks.request === 'function' ? locks : null;
}

export function openDraftDatabase(factory: IDBFactory): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = factory.open(DRAFT_DATABASE, DRAFT_DATABASE_VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      // Version 1 created only `files`; keep its records as they are.
      for (const name of [FILES_STORE, HOLDERS_STORE, MARKS_STORE])
        if (!db.objectStoreNames.contains(name)) db.createObjectStore(name);
    };
    request.onsuccess = () => {
      const db = request.result;
      // A later version must not wait on this short-lived connection.
      db.onversionchange = () => {
        db.close();
      };
      resolve(db);
    };
    request.onerror = () => {
      reject(request.error ?? new Error('Could not open the draft file database.'));
    };
  });
}

function settle(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => {
      resolve();
    };
    tx.onabort = () => {
      reject(tx.error ?? new Error('The draft file update was cancelled.'));
    };
    tx.onerror = () => {
      reject(tx.error ?? new Error('Could not update draft files.'));
    };
  });
}

function requestResult<T>(request: IDBRequest): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => {
      resolve(request.result as T);
    };
    request.onerror = () => {
      reject(request.error ?? new Error('Could not read draft files.'));
    };
  });
}

export function createBrowserDraftStore(options: BrowserDraftStoreOptions = {}) {
  const factory = options.indexedDB ?? (() => indexedDB),
    locks = options.locks ?? defaultLocks,
    storage = options.storage ?? (() => localStorage),
    randomId = options.randomId ?? (() => browserRandomId()),
    now = options.now ?? Date.now;
  // Keys this tab registered: a superset of what it holds in memory, dropped only with the tab.
  const held = new Set<string>();
  let owner: Promise<Owner | undefined> | undefined;

  /** Take this tab's owner lock before its first registration; the record follows in that write. */
  function acquireOwner(): Promise<Owner | undefined> {
    const manager = locks();
    if (!manager) return Promise.resolve(undefined);
    const id = randomId();
    return new Promise<Owner | undefined>((resolve) => {
      let granted = false;
      manager
        .request(
          `${HOLDER_LOCK_PREFIX}${id}`,
          { mode: 'exclusive' },
          () =>
            new Promise<void>((release) => {
              granted = true;
              resolve({ id, proof: 'web-lock', release });
            }),
        )
        .catch(() => {
          // A refused lock cannot prove when this tab is gone, so its keys are never collected.
          if (!granted) resolve({ id, proof: 'none', release: () => undefined });
        });
    });
  }
  function currentOwner() {
    owner ??= acquireOwner();
    return owner;
  }
  function holderRecord(current: Owner): DraftHolderRecord {
    return {
      schema: DRAFT_HOLDER_SCHEMA,
      version: DRAFT_HOLDER_VERSION,
      id: current.id,
      proof: current.proof,
      keys: [...held],
    };
  }
  /** One transaction over bytes, this tab's owner record and marks. */
  async function write(
    mode: IDBTransactionMode,
    body: (stores: { files: IDBObjectStore; marks: IDBObjectStore }, register: () => void) => void,
  ) {
    const current = await currentOwner(),
      db = await openDraftDatabase(factory());
    try {
      const tx = db.transaction([FILES_STORE, HOLDERS_STORE, MARKS_STORE], mode),
        done = settle(tx);
      try {
        body({ files: tx.objectStore(FILES_STORE), marks: tx.objectStore(MARKS_STORE) }, () => {
          if (current) tx.objectStore(HOLDERS_STORE).put(holderRecord(current), current.id);
        });
      } catch (reason) {
        // A record the store refuses (a clone error) commits none of this transaction.
        done.catch(() => undefined);
        tx.abort();
        throw reason;
      }
      await done;
    } finally {
      db.close();
    }
  }

  return {
    /** Store prepared bytes and own the key in the same transaction. */
    save(key: string, record: unknown): Promise<void> {
      return write('readwrite', ({ files, marks }, register) => {
        held.add(key);
        files.put(record, key);
        marks.delete(key);
        register();
      });
    },
    /** Own `keys`, then read their stored records in that transaction (`undefined` when absent). */
    async load(keys: readonly string[]): Promise<unknown[]> {
      const values: unknown[] = [];
      await write('readwrite', ({ files, marks }, register) => {
        keys.forEach((key, index) => {
          held.add(key);
          marks.delete(key);
          const request = files.get(key);
          request.onsuccess = () => {
            values[index] = request.result;
          };
        });
        register();
      });
      return keys.map((_, index) => values[index]);
    },
    /** Delete records the user removed, discarded or submitted, and stop owning them. */
    remove(keys: readonly string[]): Promise<void> {
      return write('readwrite', ({ files, marks }, register) => {
        for (const key of keys) {
          held.delete(key);
          files.delete(key);
          marks.delete(key);
        }
        register();
      });
    },
    /**
     * A page restored from the back/forward cache may have lost its lock: own every key again
     * under a fresh id, so no other tab ever sees a released id come back.
     */
    async renew(): Promise<void> {
      const previous = owner;
      if (!previous) return;
      owner = acquireOwner();
      await write('readwrite', (_stores, register) => {
        register();
      });
      (await previous)?.release();
    },
    /** This tab's owner id, once registered (tests and diagnostics). */
    async ownerId(): Promise<string | undefined> {
      return (await owner)?.id;
    },
    /** Collect unreferenced records once; see `draft-file-collection.ts` for the lifecycle. */
    async collect(sweepDelayMs = options.sweepDelayMs): Promise<DraftCollectionResult> {
      const manager = locks();
      if (!manager || typeof manager.query !== 'function')
        return { status: 'skipped', reason: 'Web Locks cannot prove which tabs are open' };
      const query = manager.query.bind(manager);
      let result: DraftCollectionResult = { status: 'skipped', reason: 'another tab is collecting' };
      await manager.request(COLLECTOR_LOCK, { mode: 'exclusive', ifAvailable: true }, async (lock) => {
        if (!lock) return;
        const db = await openDraftDatabase(factory());
        try {
          const first = db.transaction(HOLDERS_STORE, 'readonly'),
            firstDone = settle(first);
          const before = await requestResult<IDBValidKey[]>(first.objectStore(HOLDERS_STORE).getAllKeys());
          await firstDone;
          // Each owner took its lock before writing its record, so an owner read above whose lock
          // is absent now has released it for good.
          const snapshot = await query(),
            live = new Set(
              [...(snapshot.held ?? []), ...(snapshot.pending ?? [])].flatMap((info) =>
                info.name?.startsWith(HOLDER_LOCK_PREFIX) ? [info.name.slice(HOLDER_LOCK_PREFIX.length)] : [],
              ),
            );
          result = await collectInTransaction(db, {
            before: new Set(before.filter((key): key is string => typeof key === 'string')),
            live,
            storage,
            now,
            sweepDelayMs,
          });
        } finally {
          db.close();
        }
      });
      return result;
    },
  };
}

export type BrowserDraftStore = ReturnType<typeof createBrowserDraftStore>;

function collectInTransaction(
  db: IDBDatabase,
  context: {
    before: ReadonlySet<string>;
    live: ReadonlySet<string>;
    storage: () => Pick<Storage, 'length' | 'key' | 'getItem'>;
    now: () => number;
    sweepDelayMs: number | undefined;
  },
): Promise<DraftCollectionResult> {
  return new Promise((resolve) => {
    const tx = db.transaction([FILES_STORE, HOLDERS_STORE, MARKS_STORE], 'readwrite'),
      files = tx.objectStore(FILES_STORE),
      holders = tx.objectStore(HOLDERS_STORE),
      marks = tx.objectStore(MARKS_STORE);
    let outcome: DraftCollectionResult | undefined;
    const reads = {
      fileKeys: files.getAllKeys(),
      holderKeys: holders.getAllKeys(),
      holderValues: holders.getAll(),
      markKeys: marks.getAllKeys(),
      markValues: marks.getAll(),
    };
    let pending = Object.keys(reads).length;
    const ready = () => {
      pending -= 1;
      if (pending > 0) return;
      // Still inside the transaction: no other tab's draft write can interleave from here on.
      const pairs = (keys: IDBValidKey[], values: unknown[]) =>
        keys.map((key, index) => ({ key, value: values[index] }));
      let census;
      try {
        census = draftReferenceCensus(context.storage());
      } catch {
        census = { ok: false as const, reason: 'saved sessions could not be read' };
      }
      const plan = planDraftFileCollection({
        fileKeys: reads.fileKeys.result,
        holders: pairs(reads.holderKeys.result, reads.holderValues.result as unknown[]),
        marks: pairs(reads.markKeys.result, reads.markValues.result as unknown[]),
        holdersBeforeQuery: context.before,
        liveHolders: context.live,
        census,
        now: context.now(),
        sweepDelayMs: context.sweepDelayMs,
      });
      if (!plan.ok) {
        outcome = { status: 'aborted', reason: plan.reason };
        tx.abort();
        return;
      }
      for (const key of plan.deleteFiles) files.delete(key);
      for (const key of plan.deleteMarks) marks.delete(key);
      for (const mark of plan.putMarks) marks.put(mark.value, mark.key);
      for (const id of plan.deleteHolders) holders.delete(id);
      outcome = {
        status: 'collected',
        deleted: plan.deleteFiles,
        marked: plan.putMarks.map((mark) => mark.key),
        kept: plan.referenced.length + plan.unknown.length,
        removedOwners: plan.deleteHolders.length,
      };
    };
    for (const request of Object.values(reads)) request.onsuccess = ready;
    tx.oncomplete = () => {
      resolve(outcome ?? { status: 'aborted', reason: 'the collection read nothing' });
    };
    tx.onabort = () => {
      resolve(
        outcome?.status === 'aborted' ? outcome : { status: 'aborted', reason: 'the collection was interrupted' },
      );
    };
  });
}
