import { describe, expect, it } from 'vitest';

import { COLLECTOR_LOCK, createBrowserDraftStore, HOLDER_LOCK_PREFIX } from './browser-draft-ownership';

// The IndexedDB transactions run in real browsers (tests/browser-draft-ownership.spec.ts); these
// cover owner locks and collection preconditions with an unavailable database (HS2-9J99CX).
function unavailableDatabase(): IDBFactory {
  return {
    open: () => {
      const request = { error: new DOMException('Synthetic unavailable database') } as unknown as IDBOpenDBRequest;
      queueMicrotask(() => {
        request.onerror?.(new Event('error'));
      });
      return request;
    },
  } as unknown as IDBFactory;
}
function fakeLocks(options: { refuse?: boolean; busy?: boolean; query?: boolean } = {}) {
  const requested: string[] = [],
    released: string[] = [];
  const locks = {
    request: (name: string, _options: LockOptions, callback: (lock: Lock | null) => unknown) => {
      requested.push(name);
      if (options.refuse) return Promise.reject(new DOMException('Synthetic refusal', 'SecurityError'));
      const busy = options.busy && name === COLLECTOR_LOCK;
      return Promise.resolve(callback(busy ? null : { name, mode: 'exclusive' })).then((value) => {
        released.push(name);
        return value;
      });
    },
    ...(options.query === false ? {} : { query: () => Promise.resolve({ held: [], pending: [] }) }),
  } as unknown as LockManager;
  return { locks, requested, released };
}
const ids =
  (...values: string[]) =>
  () =>
    values.shift() ?? 'exhausted';

describe('browser draft ownership preconditions (HS2-9J99CX)', () => {
  it('skips collection where Web Locks cannot prove which tabs are open', async () => {
    const none = createBrowserDraftStore({ locks: () => null, indexedDB: unavailableDatabase });
    expect(await none.collect()).toEqual({ status: 'skipped', reason: 'Web Locks cannot prove which tabs are open' });
    const noQuery = createBrowserDraftStore({
      locks: () => fakeLocks({ query: false }).locks,
      indexedDB: unavailableDatabase,
    });
    expect((await noQuery.collect()).status).toBe('skipped');
  });

  it('skips while another tab holds the collector lock, without opening the database', async () => {
    const fake = fakeLocks({ busy: true }),
      store = createBrowserDraftStore({ locks: () => fake.locks, indexedDB: unavailableDatabase });
    expect(await store.collect()).toEqual({ status: 'skipped', reason: 'another tab is collecting' });
    expect(fake.requested).toEqual([COLLECTOR_LOCK]);
  });

  it('takes one owner lock before the first write and keeps it for the page', async () => {
    const fake = fakeLocks(),
      store = createBrowserDraftStore({
        locks: () => fake.locks,
        indexedDB: unavailableDatabase,
        randomId: ids('owner-1', 'owner-2'),
      });
    expect(await store.ownerId()).toBeUndefined();
    await expect(store.save('composer:p:f', {})).rejects.toThrow();
    await expect(store.remove(['composer:p:f'])).rejects.toThrow();
    expect(await store.ownerId()).toBe('owner-1');
    expect(fake.requested).toEqual([`${HOLDER_LOCK_PREFIX}owner-1`]);
    expect(fake.released).toEqual([]);
  });

  it('registers without a lock in a context that has none, and under a lockless owner when refused', async () => {
    const without = createBrowserDraftStore({ locks: () => null, indexedDB: unavailableDatabase });
    await expect(without.load(['composer:p:f'])).rejects.toThrow();
    expect(await without.ownerId()).toBeUndefined();
    const refused = fakeLocks({ refuse: true }),
      lockless = createBrowserDraftStore({
        locks: () => refused.locks,
        indexedDB: unavailableDatabase,
        randomId: ids('owner-r'),
      });
    await expect(lockless.save('composer:p:f', {})).rejects.toThrow();
    expect(await lockless.ownerId()).toBe('owner-r');
  });

  it('renews under a fresh id after a cache restore and only then releases the old lock', async () => {
    const fake = fakeLocks(),
      store = createBrowserDraftStore({
        locks: () => fake.locks,
        indexedDB: unavailableDatabase,
        randomId: ids('owner-1', 'owner-2'),
      });
    // Nothing owned yet: no lock to renew.
    await store.renew();
    expect(fake.requested).toEqual([]);
    await expect(store.save('composer:p:f', {})).rejects.toThrow();
    await expect(store.renew()).rejects.toThrow();
    expect(await store.ownerId()).toBe('owner-2');
    expect(fake.requested).toEqual([`${HOLDER_LOCK_PREFIX}owner-1`, `${HOLDER_LOCK_PREFIX}owner-2`]);
    // The failed write keeps the old lock: its record may still be the only owner of these keys.
    expect(fake.released).toEqual([]);
  });
});
