import { describe, expect, it, vi } from 'vitest';

import type { ChangeEvent, DriveContextUsage, DriveProviderUsage } from './api';
import { contextReadingView, createDriveContextReadings, type DriveUsageReader } from './drive-context-reading';
import { parseDriveProviderUsage } from './server-response-parsers';

const context = (patch: Partial<DriveContextUsage> = {}): DriveContextUsage => ({
  observed_at_ms: 1,
  availability: 'available',
  context_window_tokens: 272_000,
  used_tokens: 38_400,
  ...patch,
});
const usage = (value: DriveContextUsage | null): DriveProviderUsage => ({
  provider: 'codex',
  as_of_ms: 2,
  observation: { observed_at_ms: 1, context: value },
});
const event = (id: string, kind = 'drive_provider_usage') => ({ kind, id, store: 's', slug: '' }) as ChangeEvent;
const deferred = <T>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => (resolve = done));
  return { promise, resolve };
};

describe('HS2-RH6AJ3 contextReadingView', () => {
  it('shows the count, window and fill only as reported', () => {
    expect(contextReadingView(context())).toEqual({
      usedTokens: 38_400,
      windowTokens: 272_000,
      fill: 38_400 / 272_000,
      tone: 'brand',
      text: '38K / 272K',
      title: 'Context 38,400 of 272,000 tokens (14%)',
    });
    expect(contextReadingView(context({ context_window_tokens: null }))).toEqual({
      usedTokens: 38_400,
      tone: 'brand',
      text: '38K context',
      title: 'Context 38,400 tokens',
    });
  });

  it('invents nothing when counters are absent or the source is unavailable', () => {
    expect(contextReadingView(undefined)).toBeUndefined();
    expect(contextReadingView(null)).toBeUndefined();
    expect(contextReadingView(context({ used_tokens: null }))).toBeUndefined();
    expect(contextReadingView(context({ availability: 'unavailable' }))).toBeUndefined();
    expect(contextReadingView(context({ availability: 'unsupported' }))).toBeUndefined();
    // A stale reading is still the provider's last report.
    expect(contextReadingView(context({ availability: 'stale' }))?.text).toBe('38K / 272K');
  });

  it('turns warning at 80% and danger at 95%, and caps the fill', () => {
    const tone = (used: number) => contextReadingView(context({ used_tokens: used, context_window_tokens: 100 }))?.tone;
    expect([tone(79), tone(80), tone(94), tone(95), tone(100)]).toEqual([
      'brand',
      'warning',
      'warning',
      'danger',
      'danger',
    ]);
    const over = contextReadingView(context({ used_tokens: 120, context_window_tokens: 100 }));
    expect(over?.fill).toBe(1);
    expect(over?.title).toBe('Context 120 of 100 tokens (120%)');
    expect(contextReadingView(context({ used_tokens: 0 }))?.text).toBe('0 / 272K');
  });

  it('parses the route, with null observation, context and counters', () => {
    expect(parseDriveProviderUsage(usage(context()))).toEqual(usage(context()));
    expect(parseDriveProviderUsage({ provider: 'codex', as_of_ms: 2, observation: null }).observation).toBeNull();
    expect(parseDriveProviderUsage(usage(null)).observation?.context).toBeNull();
    expect(
      parseDriveProviderUsage(usage(context({ used_tokens: null, context_window_tokens: null }))).observation?.context,
    ).toMatchObject({ used_tokens: null, context_window_tokens: null });
    expect(() => parseDriveProviderUsage(usage(context({ availability: 'later' as never })))).toThrow();
    expect(() => parseDriveProviderUsage({ provider: 'codex' })).toThrow();
  });
});

describe('HS2-RH6AJ3 createDriveContextReadings', () => {
  it('reads a chat once, then only on its own change events', async () => {
    const read = vi.fn<DriveUsageReader>(() => Promise.resolve(usage(context())));
    const readings = createDriveContextReadings(read);
    expect(readings.reading('p', 'c')).toBeUndefined();
    await readings.ensure('p', 'c');
    expect(readings.ensure('p', 'c')).toBeUndefined();
    expect(read).toHaveBeenCalledTimes(1);
    expect(readings.reading('p', 'c')).toEqual(context());
    // Other kinds, other connections and other projects read nothing.
    expect(readings.applyEvents('p', [event('c', 'drive_updated'), event('other')])).toBeUndefined();
    expect(readings.applyEvents('q', [event('c')])).toBeUndefined();
    read.mockResolvedValueOnce(usage(context({ used_tokens: 90_000 })));
    // Two events for one connection in a batch read it once.
    await readings.applyEvents('p', [event('c'), event('c')]);
    expect(read).toHaveBeenCalledTimes(2);
    expect(readings.reading('p', 'c')?.used_tokens).toBe(90_000);
  });

  it('reruns one read for events during a read, keeps the last reading on failure, and forgets', async () => {
    const first = deferred<DriveProviderUsage>();
    const read = vi
      .fn<(project: string, connection: string) => Promise<DriveProviderUsage>>()
      .mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce(usage(context({ used_tokens: 2 })))
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce(usage(null));
    const readings = createDriveContextReadings(read);
    const reading = readings.ensure('p', 'c');
    void readings.applyEvents('p', [event('c')]);
    void readings.applyEvents('p', [event('c')]);
    first.resolve(usage(context({ used_tokens: 1 })));
    await reading;
    await vi.waitFor(() => {
      expect(read).toHaveBeenCalledTimes(2);
    });
    expect(readings.reading('p', 'c')?.used_tokens).toBe(2);
    await readings.applyEvents('p', [event('c')]);
    expect(readings.reading('p', 'c')?.used_tokens).toBe(2);
    // A reading the server cleared (no context yet) clears the chat's.
    await readings.applyEvents('p', [event('c')]);
    expect(readings.reading('p', 'c')).toBeUndefined();
    readings.forget('p', 'c');
    readings.forget('p', 'c');
    expect(readings.applyEvents('p', [event('c')])).toBeUndefined();
    expect(Object.keys(readings.readings.value)).toEqual([]);
  });

  it('retains exactly the open chats', async () => {
    const read = vi.fn((_project: string, connection: string) =>
      Promise.resolve(usage(context({ used_tokens: connection.length }))),
    );
    const readings = createDriveContextReadings(read);
    readings.retain([
      ['p', 'a'],
      ['q', 'bb'],
    ]);
    await vi.waitFor(() => {
      expect(readings.reading('q', 'bb')?.used_tokens).toBe(2);
    });
    expect(readings.reading('p', 'a')?.used_tokens).toBe(1);
    readings.retain([['q', 'bb']]);
    expect(readings.reading('p', 'a')).toBeUndefined();
    expect(read).toHaveBeenCalledTimes(2);
    readings.retain([]);
    expect(readings.readings.value).toEqual({});
  });

  it('resyncs only the open chats in the recovering project', async () => {
    const read = vi
      .fn<DriveUsageReader>()
      .mockResolvedValueOnce(usage(context({ used_tokens: 10 })))
      .mockResolvedValueOnce(usage(context({ used_tokens: 20 })))
      .mockResolvedValueOnce(usage(context({ used_tokens: 30 })))
      .mockResolvedValueOnce(usage(context({ used_tokens: 40 })));
    const readings = createDriveContextReadings(read);
    await readings.ensure('recovering', 'shared');
    await readings.ensure('recovering', 'other');
    await readings.ensure('recovering', 'closed');
    await readings.ensure('independent', 'shared');
    readings.forget('recovering', 'closed');

    read.mockClear();
    read.mockImplementation((_project, connection) =>
      Promise.resolve(usage(context({ used_tokens: connection === 'shared' ? 100 : 200 }))),
    );
    await readings.resync('recovering');

    expect(read).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenCalledWith('recovering', 'shared');
    expect(read).toHaveBeenCalledWith('recovering', 'other');
    expect(readings.reading('recovering', 'shared')?.used_tokens).toBe(100);
    expect(readings.reading('recovering', 'other')?.used_tokens).toBe(200);
    expect(readings.reading('recovering', 'closed')).toBeUndefined();
    expect(readings.reading('independent', 'shared')?.used_tokens).toBe(40);
  });

  it('drops a reply that lands after the chat closed or the readings were disposed', async () => {
    const pending = deferred<DriveProviderUsage>();
    const readings = createDriveContextReadings(() => pending.promise);
    const reading = readings.ensure('p', 'c');
    readings.forget('p', 'c');
    pending.resolve(usage(context()));
    await reading;
    expect(readings.readings.value).toEqual({});
    const later = deferred<DriveProviderUsage>();
    const disposed = createDriveContextReadings(() => later.promise);
    const read = disposed.ensure('p', 'c');
    disposed.dispose();
    later.resolve(usage(context()));
    await read;
    expect(disposed.readings.value).toEqual({});
    // Reopening after a close reads again.
    const again = vi.fn(() => Promise.resolve(usage(context())));
    const reopened = createDriveContextReadings(again);
    await reopened.ensure('p', 'c');
    reopened.forget('p', 'c');
    await reopened.ensure('p', 'c');
    expect(again).toHaveBeenCalledTimes(2);
  });
});
