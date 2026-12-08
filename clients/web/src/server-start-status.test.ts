import { afterEach, describe, expect, it, vi } from 'vitest';

import { MAX_SERVER_START_WAIT_MS, parseServerStartQuery, ServerStartStatus } from './server-start-status';

describe('server start status (HS2-BMZV1D)', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('starts idle and counts only real phase changes', () => {
    const status = new ServerStartStatus();
    expect(status.snapshot()).toEqual({ revision: 0, phase: 'idle' });
    status.report('finding');
    status.report('finding');
    expect(status.snapshot()).toEqual({ revision: 1, phase: 'finding' });
    status.report('ready');
    status.report('finding');
    expect(status.snapshot()).toEqual({ revision: 3, phase: 'finding' });
  });

  it('answers at once for a stale or missing cursor and arms no timer', async () => {
    vi.useFakeTimers();
    const status = new ServerStartStatus();
    status.report('starting');
    await expect(status.watch(undefined, 10_000)).resolves.toEqual({ revision: 1, phase: 'starting' });
    await expect(status.watch(0, 10_000)).resolves.toEqual({ revision: 1, phase: 'starting' });
    await expect(status.watch(1, 0)).resolves.toEqual({ revision: 1, phase: 'starting' });
    expect(vi.getTimerCount()).toBe(0);
    expect(status.waiting).toBe(0);
  });

  it('holds a current cursor until the phase changes, then wakes every waiter once', async () => {
    vi.useFakeTimers();
    const status = new ServerStartStatus();
    const first = status.watch(0, 10_000),
      second = status.watch(0, 10_000);
    expect(status.waiting).toBe(2);
    status.report('idle'); // unchanged: wakes nobody
    expect(status.waiting).toBe(2);
    status.report('connecting');
    await expect(first).resolves.toEqual({ revision: 1, phase: 'connecting' });
    await expect(second).resolves.toEqual({ revision: 1, phase: 'connecting' });
    expect(status.waiting).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('ends a wait at its bound, capped, or when the request aborts', async () => {
    vi.useFakeTimers();
    const status = new ServerStartStatus();
    const bounded = status.watch(0, 500);
    await vi.advanceTimersByTimeAsync(499);
    expect(status.waiting).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(bounded).resolves.toEqual({ revision: 0, phase: 'idle' });

    const capped = status.watch(0, 10 * MAX_SERVER_START_WAIT_MS);
    await vi.advanceTimersByTimeAsync(MAX_SERVER_START_WAIT_MS);
    await expect(capped).resolves.toEqual({ revision: 0, phase: 'idle' });

    const controller = new AbortController();
    const aborted = status.watch(0, 10_000, controller.signal);
    controller.abort();
    await expect(aborted).resolves.toEqual({ revision: 0, phase: 'idle' });
    expect(status.waiting).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
    // An already aborted request answers at once.
    await expect(status.watch(0, 10_000, controller.signal)).resolves.toEqual({ revision: 0, phase: 'idle' });
  });

  it('validates the query', () => {
    expect(parseServerStartQuery(undefined, undefined)).toEqual({ after: undefined, waitMs: 0 });
    expect(parseServerStartQuery('3', '1000')).toEqual({ after: 3, waitMs: 1000 });
    expect(parseServerStartQuery('0', String(MAX_SERVER_START_WAIT_MS * 2))).toEqual({
      after: 0,
      waitMs: MAX_SERVER_START_WAIT_MS,
    });
    for (const [after, wait] of [
      ['-1', undefined],
      ['1.5', undefined],
      ['x', undefined],
      [undefined, '-5'],
      [undefined, 'soon'],
    ] as const)
      expect(typeof parseServerStartQuery(after, wait)).toBe('string');
  });
});
