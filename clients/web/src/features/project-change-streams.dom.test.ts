import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CHANGE_STREAM_SHARED_WORKER_SETTING, createBundledChangeStreamWorker } from './project-change-streams';

/**
 * HS2-YHNKK0: the page side of the shared change stream (HS2-NP7R42). The browser tests drive the
 * worker with a fixture's dispose message; these run the page's own heartbeat timer, lease timeout
 * and pagehide listener against a stand-in SharedWorker.
 */

class FakePort {
  posted: unknown[] = [];
  closed = false;
  started = false;
  private listeners = new Map<string, Set<(event: MessageEvent) => void>>();
  start() {
    this.started = true;
  }
  close() {
    this.closed = true;
  }
  postMessage(message: unknown) {
    this.posted.push(message);
  }
  addEventListener(type: string, listener: (event: MessageEvent) => void) {
    const set = this.listeners.get(type) ?? new Set();
    set.add(listener);
    this.listeners.set(type, set);
  }
  deliver(data: unknown) {
    for (const listener of this.listeners.get('message') ?? []) listener(new MessageEvent('message', { data }));
  }
}

class FakeSharedWorker extends EventTarget {
  static created: FakeSharedWorker[] = [];
  port = new FakePort();
  constructor(
    readonly url: URL,
    readonly options: WorkerOptions,
  ) {
    super();
    FakeSharedWorker.created.push(this);
  }
}

const heartbeats = (port: FakePort) =>
  port.posted.filter((message) => (message as { type?: string }).type === 'heartbeat').length;
const disposed = (port: FakePort) =>
  port.posted.filter((message) => (message as { type?: string }).type === 'dispose').length;
const pageHide = (persisted: boolean) => {
  const event = new Event('pagehide');
  Object.defineProperty(event, 'persisted', { value: persisted });
  window.dispatchEvent(event);
};

describe('HS2-YHNKK0 shared change-stream page heartbeat and disposal', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    FakeSharedWorker.created = [];
    vi.stubGlobal('SharedWorker', FakeSharedWorker);
    localStorage.clear();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  function start() {
    const worker = createBundledChangeStreamWorker();
    if (!worker) throw new Error('No worker');
    const shared = FakeSharedWorker.created.at(-1)!;
    const errors: Event[] = [];
    worker.addEventListener('error', (event) => errors.push(event));
    return { worker, shared, port: shared.port, errors };
  }

  it('opens the shared module worker and heartbeats every 20 seconds while answered', () => {
    const { shared, port, errors, worker } = start();
    expect(shared.options).toMatchObject({ type: 'module', name: 'hotsheet-change-stream' });
    expect(port.started).toBe(true);
    vi.advanceTimersByTime(19_999);
    expect(heartbeats(port)).toBe(0);
    vi.advanceTimersByTime(1);
    expect(heartbeats(port)).toBe(1);
    // The worker answers each heartbeat, so the lease never lapses however long the page stays.
    for (let minute = 0; minute < 10; minute += 1) {
      port.deliver({ type: 'heartbeat' });
      vi.advanceTimersByTime(60_000);
    }
    expect(errors).toEqual([]);
    expect(heartbeats(port)).toBe(31);
    worker.terminate();
  });

  it('reports an error once the worker leaves heartbeats unanswered past 90 seconds', () => {
    const { port, errors, worker } = start();
    vi.advanceTimersByTime(80_000);
    expect(errors).toEqual([]);
    vi.advanceTimersByTime(20_000);
    expect(errors).toHaveLength(1);
    expect(errors[0]?.type).toBe('error');
    // While unanswered it keeps reporting instead of heartbeating.
    const sent = heartbeats(port);
    vi.advanceTimersByTime(20_000);
    expect(errors).toHaveLength(2);
    expect(heartbeats(port)).toBe(sent);
    // An answer restores the lease.
    port.deliver({ type: 'heartbeat' });
    vi.advanceTimersByTime(20_000);
    expect(errors).toHaveLength(2);
    expect(heartbeats(port)).toBe(sent + 1);
    worker.terminate();
  });

  it('keeps a page entering the back-forward cache and disposes one that is unloading', () => {
    const { port } = start();
    pageHide(true);
    expect(disposed(port)).toBe(0);
    expect(port.closed).toBe(false);
    vi.advanceTimersByTime(20_000);
    expect(heartbeats(port)).toBe(1);

    pageHide(false);
    expect(disposed(port)).toBe(1);
    expect(port.closed).toBe(true);
    const sent = port.posted.length;
    vi.advanceTimersByTime(120_000);
    expect(port.posted).toHaveLength(sent);
    // The listener is gone and a later terminate does nothing more.
    pageHide(false);
    expect(disposed(port)).toBe(1);
  });

  it('terminates once, removing its pagehide listener', () => {
    const { port, worker } = start();
    worker.terminate();
    worker.terminate();
    expect(disposed(port)).toBe(1);
    expect(port.closed).toBe(true);
    pageHide(false);
    expect(disposed(port)).toBe(1);
  });

  it('is not shared when the user turned cross-tab sharing off', () => {
    localStorage.setItem(CHANGE_STREAM_SHARED_WORKER_SETTING, 'false');
    vi.stubGlobal('Worker', undefined);
    expect(createBundledChangeStreamWorker()).toBeUndefined();
    expect(FakeSharedWorker.created).toEqual([]);
  });
});
