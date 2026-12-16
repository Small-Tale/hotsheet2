import { describe, expect, it, vi } from 'vitest';

import type { WorkerView } from './worker-view-model';
import { startWorkerViewStream, type WorkerViewClient } from './worker-view-stream';

const snapshot = (cursor: string): WorkerView => ({
  cursor,
  project_id: 'demo',
  source_id: 'git',
  workers: [],
  uncovered_sources: [],
  connection_coverage: true,
});
const tick = () =>
  new Promise<void>((resolve) => {
    queueMicrotask(resolve);
  });

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

describe('HS2-E9SR7R worker cursor stream', () => {
  it('replays the server cursor in a real long poll and aborts on navigation', async () => {
    let release: ((value: WorkerView) => void) | undefined;
    const checkoutWorkers = vi
      .fn()
      .mockResolvedValueOnce(snapshot('one'))
      .mockImplementationOnce(
        (_checkout: string, _source: string, _cursor: string, signal: AbortSignal) =>
          new Promise<WorkerView>((resolve) => {
            release = resolve;
            signal.addEventListener('abort', () => {
              resolve(snapshot('late'));
            });
          }),
      );
    const onSnapshot = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      onSnapshot,
      onError: vi.fn(),
    });
    await tick();
    await tick();
    expect(checkoutWorkers).toHaveBeenNthCalledWith(2, 'demo', 'git', 'one', expect.any(AbortSignal), {
      includePast: false,
    });
    stop();
    release?.(snapshot('late'));
    await tick();
    expect(onSnapshot).toHaveBeenCalledTimes(1);
  });

  it('backs off after a failure and resumes with a fresh snapshot instead of spinning', async () => {
    const checkoutWorkers = vi
      .fn()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce(snapshot('recovered'))
      .mockImplementation(() => new Promise(() => {}));
    const delays: number[] = [];
    let releaseDelay: (() => void) | undefined;
    const onSnapshot = vi.fn(),
      onError = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      onSnapshot,
      onError,
      delay: (ms) =>
        new Promise<void>((resolve) => {
          delays.push(ms);
          releaseDelay = resolve;
        }),
    });
    await tick();
    await tick();
    expect(delays).toEqual([1000]);
    expect(checkoutWorkers).toHaveBeenCalledTimes(1);
    releaseDelay?.();
    await tick();
    await tick();
    expect(checkoutWorkers).toHaveBeenNthCalledWith(2, 'demo', 'git', undefined, expect.any(AbortSignal), {
      includePast: false,
    });
    expect(onSnapshot).toHaveBeenCalledTimes(1);
    stop();
  });

  it('keeps the healthy source publishing while another source is held in backoff', async () => {
    const firstHealthy = { ...snapshot('healthy-one'), source_id: 'healthy' };
    const nextHealthy = { ...firstHealthy, cursor: 'healthy-two' };
    const healthyOpening = deferred<WorkerView>();
    const healthyCursor = deferred<string>();
    const healthyRead = deferred<WorkerView>();
    const retryStarted = deferred<AbortSignal>();
    const retry = deferred<undefined>();
    const unavailable = new Error('one source is offline');
    const checkoutWorkers = vi.fn<WorkerViewClient['checkoutWorkers']>((_checkout, source, after) => {
      if (source === 'unavailable') return Promise.reject(unavailable);
      if (after === undefined) return healthyOpening.promise;
      if (after === firstHealthy.cursor) return Promise.resolve(nextHealthy);
      healthyCursor.resolve(after);
      return healthyRead.promise;
    });
    const onSnapshot = vi.fn();
    const onError = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers },
      checkout: 'demo',
      sources: ['unavailable', 'healthy'],
      onSnapshot,
      onError,
      delay: (_ms, signal) => {
        retryStarted.resolve(signal);
        return retry.promise;
      },
    });
    try {
      expect(checkoutWorkers.mock.calls.map((call) => call.slice(0, 3))).toEqual([
        ['demo', 'unavailable', undefined],
        ['demo', 'healthy', undefined],
      ]);
      const retrySignal = await retryStarted.promise;
      healthyOpening.resolve(firstHealthy);
      expect(await healthyCursor.promise).toBe(nextHealthy.cursor);
      expect(onError.mock.calls).toEqual([['unavailable', unavailable]]);
      expect(onSnapshot.mock.calls).toEqual([
        ['healthy', firstHealthy],
        ['healthy', nextHealthy],
      ]);
      expect(checkoutWorkers.mock.calls.map((call) => call.slice(0, 3))).toEqual([
        ['demo', 'unavailable', undefined],
        ['demo', 'healthy', undefined],
        ['demo', 'healthy', firstHealthy.cursor],
        ['demo', 'healthy', nextHealthy.cursor],
      ]);
      stop();
      expect(retrySignal.aborted).toBe(true);
      expect(checkoutWorkers.mock.lastCall?.[3]?.aborted).toBe(true);
    } finally {
      stop();
      retry.resolve(undefined);
      healthyOpening.resolve(firstHealthy);
      healthyRead.resolve({ ...nextHealthy, cursor: 'after-stop' });
    }
    await tick();
    expect(onSnapshot).toHaveBeenCalledTimes(2);
  });

  it('HS2-KX87JC backs off repeated failures and replays a same-cursor recovery', async () => {
    const checkoutWorkers = vi
      .fn()
      .mockResolvedValueOnce(snapshot('one'))
      .mockRejectedValueOnce(new Error('first 503'))
      .mockRejectedValueOnce(new Error('second 503'))
      .mockResolvedValueOnce(snapshot('one'))
      .mockImplementation(() => new Promise(() => {}));
    const delays: number[] = [];
    const onSnapshot = vi.fn(),
      onError = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      onSnapshot,
      onError,
      delay: async (ms) => {
        delays.push(ms);
      },
    });
    await vi.waitFor(() => {
      expect(checkoutWorkers).toHaveBeenCalledTimes(5);
    });
    expect(delays).toEqual([1000, 2000]);
    expect(onError).toHaveBeenCalledTimes(2);
    expect(onSnapshot.mock.calls.map((call) => (call[1] as WorkerView).cursor)).toEqual(['one', 'one']);
    expect(checkoutWorkers).toHaveBeenNthCalledWith(2, 'demo', 'git', 'one', expect.any(AbortSignal), {
      includePast: false,
    });
    expect(checkoutWorkers).toHaveBeenNthCalledWith(3, 'demo', 'git', undefined, expect.any(AbortSignal), {
      includePast: false,
    });
    expect(checkoutWorkers).toHaveBeenNthCalledWith(5, 'demo', 'git', 'one', expect.any(AbortSignal), {
      includePast: false,
    });
    stop();
  });

  it('HS2-KX87JC caps repeated source failure backoff instead of spinning', async () => {
    let attempts = 0;
    const checkoutWorkers = vi.fn(async () => {
      attempts += 1;
      if (attempts <= 7) throw new Error('synthetic unavailable source');
      return new Promise<WorkerView>(() => {});
    });
    const delays: number[] = [];
    const stop = startWorkerViewStream({
      client: { checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      onSnapshot: vi.fn(),
      onError: vi.fn(),
      delay: async (ms) => {
        delays.push(ms);
      },
    });
    await vi.waitFor(() => {
      expect(checkoutWorkers).toHaveBeenCalledTimes(8);
    });
    expect(delays).toEqual([1000, 2000, 4000, 8000, 16000, 30000, 30000]);
    stop();
  });
});

describe('HS2-CPBSG9 past workers on request', () => {
  it('asks every read, including the first and each cursor replay, to list past workers', async () => {
    const checkoutWorkers = vi
      .fn()
      .mockResolvedValueOnce(snapshot('one'))
      .mockResolvedValueOnce(snapshot('two'))
      .mockImplementation(() => new Promise<WorkerView>(() => undefined));
    const stop = startWorkerViewStream({
      client: { checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      onSnapshot: vi.fn(),
      onError: vi.fn(),
      includePast: true,
    });
    await tick();
    await tick();
    await tick();
    expect(checkoutWorkers.mock.calls.map((call: unknown[]) => [call[2], call[4]])).toEqual([
      [undefined, { includePast: true }],
      ['one', { includePast: true }],
      ['two', { includePast: true }],
    ]);
    stop();
  });
});
