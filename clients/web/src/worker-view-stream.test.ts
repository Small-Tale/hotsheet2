import { describe, expect, it, vi } from 'vitest';

import type { RealtimeSubscriber } from './realtime-channel';
import { CHECKOUT_WORKERS_TOPIC } from './realtime-protocol';
import type { WorkerView } from './worker-view-model';
import { startWorkerViewStream, type WorkerViewChannel, type WorkerViewClient } from './worker-view-stream';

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

/** A tickets channel whose advertised topics and latest values the test drives. */
function fakeChannel() {
  const subscribers = new Map<string, RealtimeSubscriber>();
  const listeners = new Set<() => void>();
  let available: boolean | undefined;
  const channel: WorkerViewChannel = {
    subscribe: (topic, subscriber) => {
      subscribers.set(topic, subscriber);
      return () => subscribers.delete(topic);
    },
    topicAvailable: (topic) => (topic === CHECKOUT_WORKERS_TOPIC ? available : false),
    onAvailableTopics: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  return {
    channel,
    advertise(next: boolean | undefined) {
      available = next;
      for (const listener of [...listeners]) listener();
    },
    latest(topic: string, data: unknown) {
      subscribers.get(topic)?.onLatest?.({ topic, version: 1, data });
    },
    following: () => [...subscribers.keys()],
    watching: () => listeners.size,
  };
}

/** Reads answered in order per call; an exhausted queue holds the read open until aborted. */
function queuedReads(answers: Array<WorkerView | Error>) {
  const signals: AbortSignal[] = [];
  const checkoutWorkers = vi.fn<WorkerViewClient['checkoutWorkers']>((_checkout, _source, _after, signal) => {
    if (signal) signals.push(signal);
    const next = answers.shift();
    if (!next) return new Promise<WorkerView>(() => undefined);
    return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
  });
  return { checkoutWorkers, signals, asked: () => checkoutWorkers.mock.calls.map((call) => [call[1], call[2]]) };
}

const settle = () =>
  new Promise<void>((resolve) => {
    setTimeout(resolve, 0);
  });
const cursors = (onSnapshot: ReturnType<typeof vi.fn>) =>
  onSnapshot.mock.calls.map((call: unknown[]) => [call[0], (call[1] as WorkerView).cursor]);

describe('HS2-RK9DY5 worker views on the tickets channel', () => {
  it('follows each source after one opening read, reporting each cursor once and never long polling', async () => {
    const fake = fakeChannel();
    const reads = queuedReads([snapshot('one')]);
    const onSnapshot = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers: reads.checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      channel: fake.channel,
      onSnapshot,
      onError: vi.fn(),
    });
    expect(fake.following()).toEqual(['checkout_workers:git']);
    await settle();
    expect(cursors(onSnapshot)).toEqual([['git', 'one']]);
    fake.advertise(true);
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('one') });
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('two') });
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('two') });
    await settle();
    expect(cursors(onSnapshot)).toEqual([
      ['git', 'one'],
      ['git', 'two'],
    ]);
    expect(reads.asked()).toEqual([['git', undefined]]);
    stop();
    expect(fake.following()).toEqual([]);
    expect(fake.watching()).toBe(0);
    expect(reads.signals.every((signal) => signal.aborted)).toBe(true);
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('late') });
    expect(onSnapshot).toHaveBeenCalledTimes(2);
  });

  it('follows the past-workers topic when past workers are asked for (HS2-CPBSG9)', () => {
    const fake = fakeChannel();
    const reads = queuedReads([snapshot('one')]);
    const stop = startWorkerViewStream({
      client: { checkoutWorkers: reads.checkoutWorkers },
      checkout: 'demo',
      sources: ['git', 'other'],
      channel: fake.channel,
      includePast: true,
      onSnapshot: vi.fn(),
      onError: vi.fn(),
    });
    expect(fake.following()).toEqual(['checkout_workers_past:git', 'checkout_workers_past:other']);
    expect(reads.checkoutWorkers.mock.calls.map((call) => call[4])).toEqual([
      { includePast: true },
      { includePast: true },
    ]);
    stop();
  });

  it('keeps the cursor long poll on a host that does not advertise the topic, reusing the opening read', async () => {
    const fake = fakeChannel();
    const reads = queuedReads([snapshot('one'), snapshot('two')]);
    const onSnapshot = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers: reads.checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      channel: fake.channel,
      onSnapshot,
      onError: vi.fn(),
    });
    fake.advertise(false);
    await settle();
    expect(reads.asked()).toEqual([
      ['git', undefined],
      ['git', 'one'],
      ['git', 'two'],
    ]);
    expect(cursors(onSnapshot)).toEqual([
      ['git', 'one'],
      ['git', 'two'],
    ]);
    // A value for an unadvertised topic is ignored.
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('pushed') });
    expect(onSnapshot).toHaveBeenCalledTimes(2);
    stop();
    expect(reads.signals.at(-1)?.aborted).toBe(true);
  });

  it('falls back to the long poll from the last cursor while a source is unavailable, then returns', async () => {
    const fake = fakeChannel();
    const reads = queuedReads([snapshot('one')]);
    const onSnapshot = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers: reads.checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      channel: fake.channel,
      onSnapshot,
      onError: vi.fn(),
    });
    fake.advertise(true);
    await settle();
    fake.latest('checkout_workers:git', { state: 'unavailable' });
    await settle();
    expect(reads.asked()).toEqual([
      ['git', undefined],
      ['git', 'one'],
    ]);
    const held = reads.signals.at(-1);
    expect(held?.aborted).toBe(false);
    // A second unavailable value does not start another poll.
    fake.latest('checkout_workers:git', { state: 'unavailable' });
    expect(reads.asked()).toHaveLength(2);
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('two') });
    expect(held?.aborted).toBe(true);
    expect(cursors(onSnapshot)).toEqual([
      ['git', 'one'],
      ['git', 'two'],
    ]);
    // Renegotiation that still advertises the topic keeps the channel; one without it polls again.
    fake.advertise(true);
    expect(reads.asked()).toHaveLength(2);
    fake.advertise(false);
    expect(reads.asked()).toEqual([
      ['git', undefined],
      ['git', 'one'],
      ['git', 'two'],
    ]);
    stop();
  });

  it('reports a malformed value, polls, and lets a later value clear the error', async () => {
    const fake = fakeChannel();
    const opening = new Error('opening read failed');
    const reads = queuedReads([opening]);
    const onSnapshot = vi.fn(),
      onError = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers: reads.checkoutWorkers },
      checkout: 'demo',
      sources: ['git'],
      channel: fake.channel,
      onSnapshot,
      onError,
      delay: () => new Promise<void>(() => undefined),
    });
    fake.advertise(true);
    await settle();
    expect(onError.mock.calls).toEqual([['git', opening]]);
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('one') });
    expect(cursors(onSnapshot)).toEqual([['git', 'one']]);
    fake.latest('checkout_workers:git', { state: 'ready', view: { cursor: 'broken' } });
    expect(onError).toHaveBeenCalledTimes(2);
    expect(reads.asked()).toEqual([
      ['git', undefined],
      ['git', undefined],
    ]);
    // The same cursor after an error is reported again, so the warning clears (HS2-KX87JC).
    fake.latest('checkout_workers:git', { state: 'ready', view: snapshot('one') });
    expect(cursors(onSnapshot)).toEqual([
      ['git', 'one'],
      ['git', 'one'],
    ]);
    stop();
  });

  it('keeps one source on the channel while another polls', async () => {
    const fake = fakeChannel();
    const reads = queuedReads([snapshot('a1'), snapshot('b1')]);
    const onSnapshot = vi.fn();
    const stop = startWorkerViewStream({
      client: { checkoutWorkers: reads.checkoutWorkers },
      checkout: 'demo',
      sources: ['a', 'b'],
      channel: fake.channel,
      onSnapshot,
      onError: vi.fn(),
    });
    fake.advertise(true);
    await settle();
    fake.latest('checkout_workers:a', { state: 'unavailable' });
    fake.latest('checkout_workers:b', { state: 'ready', view: snapshot('b2') });
    await settle();
    expect(reads.asked()).toEqual([
      ['a', undefined],
      ['b', undefined],
      ['a', 'a1'],
    ]);
    expect(cursors(onSnapshot)).toEqual([
      ['a', 'a1'],
      ['b', 'b1'],
      ['b', 'b2'],
    ]);
    stop();
  });
});
