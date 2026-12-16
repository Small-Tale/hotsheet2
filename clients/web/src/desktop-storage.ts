import { browserRandomId } from './browser-id';
import { DESKTOP_STORAGE_PATH, desktopStorageKey, parseDesktopStorageSnapshot } from './desktop-storage-contract';
import { responseJsonBody } from './json-value';

/**
 * HS2-E8RK5S: this origin's writes the bridge has not acknowledged, as key → a hash of the bridge value
 * each replaced. It lives in this origin's own storage, outside the synced `hotsheet.` keys, so a
 * same-origin reload can tell its own newer value from the bridge's older snapshot. A new origin (a
 * desktop relaunch on another port) has none and takes the snapshot as before.
 */
export const DESKTOP_STORAGE_UNACKNOWLEDGED_KEY = 'hotsheet-desktop-storage-unacknowledged.v1';

/** A short stable digest (cyrb53), so the journal never copies preference values. */
export function desktopStorageValueDigest(value: string | null): string {
  if (value === null) return 'absent';
  let h1 = 0xdeadbeef,
    h2 = 0x41c6ce57;
  for (let index = 0; index < value.length; index++) {
    const code = value.charCodeAt(index);
    h1 = Math.imul(h1 ^ code, 2654435761);
    h2 = Math.imul(h2 ^ code, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return `${value.length}:${(4294967296 * (2097151 & h2) + (h1 >>> 0)).toString(36)}`;
}

function readUnacknowledged(storage: Storage): Map<string, string> {
  try {
    const stored: unknown = JSON.parse(storage.getItem(DESKTOP_STORAGE_UNACKNOWLEDGED_KEY) ?? '{}');
    if (stored && typeof stored === 'object' && !Array.isArray(stored))
      return new Map(
        Object.entries(stored).filter(
          (entry): entry is [string, string] => desktopStorageKey(entry[0]) && typeof entry[1] === 'string',
        ),
      );
  } catch {
    // An unreadable journal reads as none: the snapshot wins, as before HS2-E8RK5S.
  }
  return new Map();
}

/** Hydrate before application defaults run; a desktop bridge's ephemeral port is not its identity. */
export async function initializeDesktopStorage(
  host: Pick<Window, 'localStorage' | 'addEventListener' | 'removeEventListener'> = window,
  fetcher: typeof fetch = fetch,
) {
  const storage = host.localStorage,
    response = await fetcher(DESKTOP_STORAGE_PATH, { cache: 'no-store' });
  if (!response.ok) throw new Error('Could not load desktop preferences.');
  const snapshot = parseDesktopStorageSnapshot(await responseJsonBody(response)),
    known = new Set(snapshot.map((entry) => entry.key)),
    prototype = Object.getPrototypeOf(storage) as Storage,
    originalSet = Object.getOwnPropertyDescriptor(prototype, 'setItem')?.value as Storage['setItem'],
    originalRemove = Object.getOwnPropertyDescriptor(prototype, 'removeItem')?.value as Storage['removeItem'],
    originalClear = Object.getOwnPropertyDescriptor(prototype, 'clear')?.value as Storage['clear'],
    pending = new Map<string, { value: string | null; revision: number }>(),
    clientId = browserRandomId(),
    // What the bridge holds for each key, as far as this page knows (snapshot, then each acknowledgement).
    bridge = new Map(snapshot.map(({ key, value }) => [key, value])),
    unacknowledged = readUnacknowledged(storage);
  let revision = 0;
  const writeJournal = () => {
    if (unacknowledged.size)
      originalSet.call(storage, DESKTOP_STORAGE_UNACKNOWLEDGED_KEY, JSON.stringify(Object.fromEntries(unacknowledged)));
    else originalRemove.call(storage, DESKTOP_STORAGE_UNACKNOWLEDGED_KEY);
  };
  // HS2-E8RK5S: a value this origin wrote that the bridge never acknowledged stays, and is sent again,
  // while the bridge still holds the value it replaced. An acknowledged value, or a newer one another
  // window saved, ends the entry and the snapshot applies.
  const keepLocal = new Set<string>();
  for (const [key, base] of unacknowledged) {
    const current = bridge.get(key) ?? null,
      local = storage.getItem(key);
    if (current !== local && desktopStorageValueDigest(current) === base) keepLocal.add(key);
    else unacknowledged.delete(key);
  }
  for (const { key, value } of snapshot) {
    if (keepLocal.has(key)) continue;
    if (value === null) originalRemove.call(storage, key);
    else originalSet.call(storage, key, value);
  }
  for (const key of keepLocal) pending.set(key, { value: storage.getItem(key), revision: ++revision });
  // Import only visible legacy origin data. Abandoned random-port origins cannot be read here.
  for (let index = 0; index < storage.length; index++) {
    const key = storage.key(index);
    if (key && desktopStorageKey(key) && !known.has(key) && !pending.has(key))
      pending.set(key, { value: storage.getItem(key), revision: ++revision });
  }
  writeJournal();
  /** Record a local write; its entry keeps the bridge value of the first unacknowledged write. */
  const recordLocal = (key: string) => {
    if (!unacknowledged.has(key)) unacknowledged.set(key, desktopStorageValueDigest(bridge.get(key) ?? null));
  };
  let running: Promise<void> | undefined,
    closeRequested = false,
    nativeClosing = 0;
  const closeSent = new Map<string, number>();
  async function persist(key: string, mutation: { value: string | null; revision: number }, closing = false) {
    const body = JSON.stringify({ key, ...mutation, clientId }),
      keepalive = new Blob([body]).size < 60_000;
    if (closing && !keepalive) return;
    const result = await fetcher(DESKTOP_STORAGE_PATH, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body,
      // The browser's keepalive budget is 64 KiB; larger drafts use an ordinary request.
      keepalive: !nativeClosing && keepalive,
    });
    if (!result.ok) throw new Error('Could not save desktop preferences.');
    bridge.set(key, mutation.value);
    if (pending.get(key) === mutation) {
      pending.delete(key);
      unacknowledged.delete(key);
    } else if (unacknowledged.has(key))
      // A newer local write is still on its way; the bridge now holds this one.
      unacknowledged.set(key, desktopStorageValueDigest(mutation.value));
    writeJournal();
  }
  function flush(): Promise<void> {
    if (running) return running;
    running = (async () => {
      const failed = new Set<string>();
      while (pending.size) {
        const first = [...pending].find(([key]) => !failed.has(key));
        if (!first) break;
        try {
          await persist(...first);
        } catch {
          // A rejected draft must not prevent unrelated project/settings writes.
          failed.add(first[0]);
        }
      }
      if (failed.size) throw new Error('Could not save desktop preferences.');
    })().finally(() => {
      running = undefined;
    });
    return running;
  }
  let report: ((message: string) => void) | undefined;
  const reportFailure = () => {
    // Keep pending entries for the next mutation/pagehide; never report preference content. Before the
    // application mounts there is no surface to show it on; afterwards it is a toast (HS2-2J1VE6).
    const message = 'Could not save desktop preferences. Pending changes will be retried.';
    if (report) report(message);
    else console.error(message);
  };
  const save = () => {
    if (closeRequested && !nativeClosing) {
      for (const [key, mutation] of pending) {
        if (closeSent.get(key) === mutation.revision) continue;
        closeSent.set(key, mutation.revision);
        void persist(key, mutation, true).catch(() => {
          if (closeSent.get(key) === mutation.revision) closeSent.delete(key);
          reportFailure();
        });
      }
      return;
    }
    void flush().catch(reportFailure);
  };
  prototype.setItem = function (key: string, value: string) {
    originalSet.call(this, key, value);
    if (this === storage && desktopStorageKey(key)) {
      pending.set(key, { value, revision: ++revision });
      recordLocal(key);
      writeJournal();
      save();
    }
  };
  prototype.removeItem = function (key: string) {
    originalRemove.call(this, key);
    if (this === storage && desktopStorageKey(key)) {
      pending.set(key, { value: null, revision: ++revision });
      recordLocal(key);
      writeJournal();
      save();
    }
  };
  prototype.clear = function () {
    const keys = Array.from({ length: this.length }, (_, index) => this.key(index));
    originalClear.call(this);
    if (this === storage) {
      for (const key of keys)
        if (key && desktopStorageKey(key)) {
          pending.set(key, { value: null, revision: ++revision });
          recordLocal(key);
        }
      // Clearing also removed the journal; write back what is still unacknowledged.
      writeJournal();
      save();
    }
  };
  const closing = () => {
    // Runtime pagehide handlers registered after this one also save immediately.
    closeRequested = true;
    save();
  };
  const reopening = () => {
    closeRequested = false;
    closeSent.clear();
    save();
  };
  host.addEventListener('pagehide', closing);
  host.addEventListener('pageshow', reopening);
  await flush().catch(reportFailure);
  return {
    flush,
    /** Show later save failures to the person instead of only the console (HS2-2J1VE6). */
    reportFailuresTo(reporter: (message: string) => void) {
      report = reporter;
    },
    async flushForNativeClose() {
      // HS2-E0H7S0: keep the native window/bridge alive until ordinary requests drain,
      // including revisions produced while an older request is in flight.
      nativeClosing++;
      try {
        do {
          await flush();
        } while (pending.size);
      } finally {
        nativeClosing--;
      }
    },
    dispose() {
      prototype.setItem = originalSet;
      prototype.removeItem = originalRemove;
      prototype.clear = originalClear;
      host.removeEventListener('pagehide', closing);
      host.removeEventListener('pageshow', reopening);
    },
  };
}
