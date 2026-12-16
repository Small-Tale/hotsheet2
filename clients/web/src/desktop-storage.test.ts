import { describe, expect, it, vi } from 'vitest';

import {
  DESKTOP_STORAGE_UNACKNOWLEDGED_KEY,
  desktopStorageValueDigest,
  initializeDesktopStorage,
} from './desktop-storage';
import { DESKTOP_STORAGE_PATH } from './desktop-storage-contract';

function browser(entries: Record<string, string> = {}) {
  class MemoryStorage implements Storage {
    private values = new Map(Object.entries(entries));
    get length() {
      return this.values.size;
    }
    key(index: number) {
      return [...this.values.keys()][index] ?? null;
    }
    getItem(key: string) {
      return this.values.get(key) ?? null;
    }
    setItem(key: string, value: string) {
      this.values.set(key, value);
    }
    removeItem(key: string) {
      this.values.delete(key);
    }
    clear() {
      this.values.clear();
    }
  }
  const events = new EventTarget(),
    localStorage = new MemoryStorage();
  return {
    localStorage,
    addEventListener: events.addEventListener.bind(events),
    removeEventListener: events.removeEventListener.bind(events),
    events,
    MemoryStorage,
  };
}
function transport(initial: Array<{ key: string; value: string | null }> = []) {
  const saved = new Map(initial.map(({ key, value }) => [key, value]));
  const fetcher = vi.fn<typeof fetch>(async (url, options) => {
    expect(url).toBe(DESKTOP_STORAGE_PATH);
    if (!options?.method) return Response.json([...saved].map(([key, value]) => ({ key, value })));
    if (typeof options.body !== 'string') throw new Error('Expected JSON string body.');
    const entry = JSON.parse(options.body) as { key: string; value: string | null };
    saved.set(entry.key, entry.value);
    return new Response(null, { status: 204 });
  });
  return { saved, fetcher };
}
describe('desktop browser storage (HS2-RKZKX7)', () => {
  it('hydrates before defaults, imports visible old data, and honors tombstones', async () => {
    const host = browser({
      'hotsheet.open-projects': '["/synthetic/project"]',
      'hotsheet.removed': 'old',
      other: 'private',
    });
    const { saved, fetcher } = transport([
      { key: 'hotsheet.layout', value: 'board' },
      { key: 'hotsheet.removed', value: null },
    ]);
    const persistence = await initializeDesktopStorage(host, fetcher);
    expect(host.localStorage.getItem('hotsheet.layout')).toBe('board');
    expect(host.localStorage.getItem('hotsheet.removed')).toBeNull();
    expect(saved.get('hotsheet.open-projects')).toBe('["/synthetic/project"]');
    expect(saved.has('other')).toBe(false);
    persistence.dispose();
  });
  it('restores projects/settings in fresh origins, then removes, clears and refills', async () => {
    const { saved, fetcher } = transport();
    const first = browser(),
      one = await initializeDesktopStorage(first, fetcher);
    first.localStorage.setItem('hotsheet.open-projects', '["/synthetic/project"]');
    first.localStorage.setItem('hotsheet.layout', 'list');
    first.localStorage.setItem('hotsheet.layout', 'board');
    await one.flush();
    one.dispose();
    const second = browser(),
      two = await initializeDesktopStorage(second, fetcher);
    expect(second.localStorage.getItem('hotsheet.open-projects')).toBe('["/synthetic/project"]');
    expect(second.localStorage.getItem('hotsheet.layout')).toBe('board');
    const session = new second.MemoryStorage();
    session.setItem('hotsheet.session-only', 'ignored');
    second.localStorage.removeItem('hotsheet.layout');
    await two.flush();
    expect(saved.get('hotsheet.layout')).toBeNull();
    second.localStorage.clear();
    await two.flush();
    expect(saved.get('hotsheet.open-projects')).toBeNull();
    second.localStorage.setItem('hotsheet.layout', 'settings');
    await two.flush();
    two.dispose();
    const three = await initializeDesktopStorage(first, fetcher);
    expect(first.localStorage.getItem('hotsheet.layout')).toBe('settings');
    expect(first.localStorage.getItem('hotsheet.open-projects')).toBeNull();
    expect(saved.has('hotsheet.session-only')).toBe(false);
    three.dispose();
  });
  it('retains failed writes and retries on page hide without logging values', async () => {
    const host = browser(),
      { saved, fetcher } = transport(),
      persistence = await initializeDesktopStorage(host, fetcher);
    fetcher.mockResolvedValueOnce(new Response(null, { status: 503 }));
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    host.localStorage.setItem('hotsheet.layout', 'board');
    await expect(persistence.flush()).rejects.toThrow('Could not save');
    host.events.dispatchEvent(new Event('pagehide'));
    await persistence.flush();
    expect(saved.get('hotsheet.layout')).toBe('board');
    expect(error).toHaveBeenCalledWith('Could not save desktop preferences. Pending changes will be retried.');
    error.mockRestore();
    persistence.dispose();
  });
  it('reports later save failures to the mounted app instead of the console (HS2-2J1VE6)', async () => {
    const host = browser(),
      { saved, fetcher } = transport(),
      persistence = await initializeDesktopStorage(host, fetcher),
      shown: string[] = [];
    persistence.reportFailuresTo((message) => shown.push(message));
    fetcher.mockResolvedValueOnce(new Response(null, { status: 503 }));
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    host.localStorage.setItem('hotsheet.layout', 'list');
    await vi.waitFor(() => {
      expect(shown).toEqual(['Could not save desktop preferences. Pending changes will be retried.']);
    });
    expect(error).not.toHaveBeenCalled();
    expect(shown.join()).not.toContain('list');
    await persistence.flush();
    expect(saved.get('hotsheet.layout')).toBe('list');
    error.mockRestore();
    persistence.dispose();
  });
  it('starts queued small keepalive writes during pagehide while an older write is pending', async () => {
    const host = browser(),
      { fetcher } = transport(),
      persistence = await initializeDesktopStorage(host, fetcher);
    let release!: (response: Response) => void;
    fetcher.mockImplementationOnce(
      () =>
        new Promise<Response>((resolve) => {
          release = resolve;
        }),
    );
    host.localStorage.setItem('hotsheet.layout', 'list');
    host.localStorage.setItem('hotsheet.layout', 'board');
    host.localStorage.setItem('hotsheet.other', 'changed');
    host.events.addEventListener('pagehide', () => {
      host.localStorage.setItem('hotsheet.layout', 'settings');
    });
    host.events.dispatchEvent(new Event('pagehide'));
    const bodies = fetcher.mock.calls.slice(1).map(([, options]) => options);
    expect(bodies).toHaveLength(4);
    expect(bodies.every((options) => options?.keepalive === true)).toBe(true);
    expect(bodies.at(-1)?.body).toContain('settings');
    release(new Response(null, { status: 204 }));
    await persistence.flush();
    persistence.dispose();
  });

  it('keeps a rejected legacy draft pending while importing and saving unrelated settings', async () => {
    const host = browser({ 'hotsheet.draft': 'synthetic draft', 'hotsheet.layout': 'board' }),
      { saved, fetcher } = transport(),
      delegate = fetcher.getMockImplementation()!;
    fetcher.mockImplementation((url, options) => {
      if (typeof options?.body === 'string' && options.body.includes('hotsheet.draft'))
        return Promise.resolve(new Response(null, { status: 413 }));
      return delegate(url, options);
    });
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const persistence = await initializeDesktopStorage(host, fetcher);
    expect(saved.get('hotsheet.layout')).toBe('board');
    host.localStorage.setItem('hotsheet.layout', 'settings');
    await expect(persistence.flush()).rejects.toThrow('Could not save');
    expect(saved.get('hotsheet.layout')).toBe('settings');
    expect(host.localStorage.getItem('hotsheet.draft')).toBe('synthetic draft');
    error.mockRestore();
    persistence.dispose();
  });

  it('preserves visible data on malformed/unavailable startup snapshots', async () => {
    for (const response of [new Response(null, { status: 503 }), Response.json([{ key: '../escape', value: 'bad' }])]) {
      const host = browser({ 'hotsheet.layout': 'board' });
      await expect(
        initializeDesktopStorage(
          host,
          vi.fn(async () => response),
        ),
      ).rejects.toThrow();
      expect(host.localStorage.getItem('hotsheet.layout')).toBe('board');
    }
  });

  it('HS2-E0H7S0 drains large later recovery revisions behind a held old write before native close', async () => {
    const host = browser(),
      { saved, fetcher } = transport(),
      persistence = await initializeDesktopStorage(host, fetcher),
      ordinary = fetcher.getMockImplementation()!;
    let release!: () => void;
    fetcher.mockImplementationOnce(
      (url, options) =>
        new Promise<Response>((resolve) => {
          release = () => void ordinary(url, options).then(resolve);
        }),
    );
    host.localStorage.setItem('hotsheet.draft', '界'.repeat(24000));
    host.events.addEventListener('pagehide', () => {
      host.localStorage.setItem('hotsheet.draft', '界'.repeat(32000));
    });
    host.events.dispatchEvent(new Event('pagehide'));
    let closed = false;
    const close = persistence.flushForNativeClose().then(() => {
      closed = true;
    });
    expect(fetcher.mock.calls).toHaveLength(2);
    expect(closed).toBe(false);
    release();
    await close;
    expect(saved.get('hotsheet.draft')).toBe('界'.repeat(32000));
    expect(fetcher.mock.calls.at(-1)?.[1]?.keepalive).toBe(false);
    const count = fetcher.mock.calls.length;
    host.localStorage.setItem('hotsheet.draft', '界'.repeat(32000));
    await persistence.flush();
    expect(fetcher.mock.calls).toHaveLength(count + 1); // ordinary repeat writes retain their existing semantics
    persistence.dispose();
  });

  it('HS2-E0H7S0 preserves ordinary repeated setting writes when retrying a retained failure', async () => {
    const host = browser(),
      { saved, fetcher } = transport(),
      persistence = await initializeDesktopStorage(host, fetcher),
      report = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    fetcher.mockResolvedValueOnce(new Response(null, { status: 503 }));
    host.localStorage.setItem('hotsheet.layout', 'board');
    await expect(persistence.flush()).rejects.toThrow('Could not save');
    host.localStorage.setItem('hotsheet.layout', 'board');
    await persistence.flush();
    expect(saved.get('hotsheet.layout')).toBe('board');
    const revisions = fetcher.mock.calls.slice(1).map(([, options]) => {
      if (typeof options?.body !== 'string') throw new Error('Expected JSON string body.');
      return (JSON.parse(options.body) as { revision: number }).revision;
    });
    expect(revisions).toEqual([1, 2]);
    report.mockRestore();
    persistence.dispose();
  });
});

describe('HS2-E8RK5S a same-origin reload keeps an unacknowledged preference', () => {
  const OPEN = 'hotsheet.open-projects',
    one = '["/synthetic/one"]',
    two = '["/synthetic/one","/synthetic/two"]';

  /** A bridge whose writes the test can hold: `queued` writes reach it but apply only on release. */
  function heldBridge(initial: Array<{ key: string; value: string | null }>) {
    const saved = new Map(initial.map(({ key, value }) => [key, value])),
      puts: Array<{ key: string; value: string | null }> = [];
    let hold: 'never-arrives' | 'queued' | undefined;
    const queued: Array<() => void> = [];
    const fetcher = vi.fn<typeof fetch>(async (_url, options) => {
      if (!options?.method) return Response.json([...saved].map(([key, value]) => ({ key, value })));
      const entry = JSON.parse(options.body as string) as { key: string; value: string | null };
      puts.push(entry);
      if (hold === 'never-arrives') return new Promise<Response>(() => {});
      if (hold === 'queued') {
        // The bridge parsed the write, but its rename has not landed and it never answers this page.
        queued.push(() => saved.set(entry.key, entry.value));
        return new Promise<Response>(() => {});
      }
      saved.set(entry.key, entry.value);
      return new Response(null, { status: 204 });
    });
    return {
      saved,
      puts,
      fetcher,
      hold: (mode: typeof hold) => {
        hold = mode;
      },
      land: () => {
        queued.splice(0).forEach((apply) => {
          apply();
        });
      },
    };
  }
  const journal = (host: ReturnType<typeof browser>) => host.localStorage.getItem(DESKTOP_STORAGE_UNACKNOWLEDGED_KEY);

  for (const ordering of ['never-arrives', 'queued'] as const)
    it(`keeps and resends a newer project list whose write ${ordering === 'queued' ? 'the bridge queued but had not applied' : 'never reached the bridge'}`, async () => {
      const host = browser(),
        bridge = heldBridge([{ key: OPEN, value: one }]);
      const first = await initializeDesktopStorage(host, bridge.fetcher);
      expect(host.localStorage.getItem(OPEN)).toBe(one);
      bridge.hold(ordering);
      host.localStorage.setItem(OPEN, two);
      await vi.waitFor(() => {
        expect(bridge.puts.at(-1)).toEqual(expect.objectContaining({ key: OPEN, value: two }));
      });
      expect(bridge.saved.get(OPEN)).toBe(one);
      // The journal names the key, never the value.
      expect(journal(host)).toContain(OPEN);
      expect(journal(host)).not.toContain('synthetic');
      first.dispose();

      // Same-origin reload: the bridge still answers with the older one-project snapshot.
      bridge.hold(undefined);
      const reloaded = await initializeDesktopStorage(host, bridge.fetcher);
      expect(host.localStorage.getItem(OPEN)).toBe(two);
      await reloaded.flush();
      expect(bridge.saved.get(OPEN)).toBe(two);
      expect(journal(host)).toBeNull();
      // A queued write that lands late carries the same value.
      bridge.land();
      expect(bridge.saved.get(OPEN)).toBe(two);
      reloaded.dispose();

      const again = await initializeDesktopStorage(host, bridge.fetcher);
      expect(host.localStorage.getItem(OPEN)).toBe(two);
      again.dispose();
    });

  it('takes the snapshot once the write was acknowledged before the reload', async () => {
    const host = browser(),
      bridge = heldBridge([{ key: OPEN, value: one }]);
    const first = await initializeDesktopStorage(host, bridge.fetcher);
    host.localStorage.setItem(OPEN, two);
    await first.flush();
    expect(journal(host)).toBeNull();
    first.dispose();
    const puts = bridge.puts.length;
    const reloaded = await initializeDesktopStorage(host, bridge.fetcher);
    expect(host.localStorage.getItem(OPEN)).toBe(two);
    await reloaded.flush();
    expect(bridge.puts).toHaveLength(puts);
    reloaded.dispose();
  });

  it("lets another window's acknowledged newer value win over this origin's unacknowledged one", async () => {
    const host = browser(),
      bridge = heldBridge([{ key: OPEN, value: one }]);
    const first = await initializeDesktopStorage(host, bridge.fetcher);
    bridge.hold('never-arrives');
    host.localStorage.setItem(OPEN, two);
    await vi.waitFor(() => {
      expect(bridge.puts).toHaveLength(1);
    });
    first.dispose();
    // Another window (another origin) saved a different list, and the bridge acknowledged it.
    const other = '["/synthetic/three"]';
    bridge.saved.set(OPEN, other);
    bridge.hold(undefined);
    const reloaded = await initializeDesktopStorage(host, bridge.fetcher);
    expect(host.localStorage.getItem(OPEN)).toBe(other);
    await reloaded.flush();
    expect(bridge.saved.get(OPEN)).toBe(other);
    expect(bridge.puts).toHaveLength(1);
    expect(journal(host)).toBeNull();
    reloaded.dispose();
  });

  it('keeps an unacknowledged removal and an authoritative tombstone', async () => {
    const host = browser(),
      bridge = heldBridge([
        { key: OPEN, value: one },
        { key: 'hotsheet.removed', value: null },
      ]);
    const first = await initializeDesktopStorage(host, bridge.fetcher);
    bridge.hold('never-arrives');
    host.localStorage.removeItem(OPEN);
    await vi.waitFor(() => {
      expect(bridge.puts).toHaveLength(1);
    });
    first.dispose();
    bridge.hold(undefined);
    const reloaded = await initializeDesktopStorage(host, bridge.fetcher);
    expect(host.localStorage.getItem(OPEN)).toBeNull();
    await reloaded.flush();
    expect(bridge.saved.get(OPEN)).toBeNull();
    expect(host.localStorage.getItem('hotsheet.removed')).toBeNull();
    reloaded.dispose();
  });

  it('keeps the base of the first unacknowledged write across rapid edits, then clears on acknowledgement', async () => {
    const host = browser(),
      bridge = heldBridge([{ key: OPEN, value: one }]);
    const first = await initializeDesktopStorage(host, bridge.fetcher);
    bridge.hold('never-arrives');
    host.localStorage.setItem(OPEN, two);
    host.localStorage.setItem(OPEN, '["/synthetic/four"]');
    const recorded = journal(host);
    expect(JSON.parse(recorded!)).toEqual({ [OPEN]: desktopStorageValueDigest(one) });
    first.dispose();
    bridge.hold(undefined);
    const reloaded = await initializeDesktopStorage(host, bridge.fetcher);
    expect(host.localStorage.getItem(OPEN)).toBe('["/synthetic/four"]');
    await reloaded.flush();
    expect(bridge.saved.get(OPEN)).toBe('["/synthetic/four"]');
    expect(journal(host)).toBeNull();
    reloaded.dispose();
  });

  it('reads an unreadable journal as none', async () => {
    const host = browser({ [DESKTOP_STORAGE_UNACKNOWLEDGED_KEY]: '{not json', [OPEN]: two }),
      bridge = heldBridge([{ key: OPEN, value: one }]);
    const reloaded = await initializeDesktopStorage(host, bridge.fetcher);
    expect(host.localStorage.getItem(OPEN)).toBe(one);
    expect(journal(host)).toBeNull();
    reloaded.dispose();
  });

  it('digests values without keeping them', () => {
    expect(desktopStorageValueDigest(null)).toBe('absent');
    expect(desktopStorageValueDigest('')).not.toBe('absent');
    expect(desktopStorageValueDigest(one)).toBe(desktopStorageValueDigest(one));
    expect(desktopStorageValueDigest(one)).not.toBe(desktopStorageValueDigest(two));
    expect(desktopStorageValueDigest(one)).not.toContain('synthetic');
  });
});
