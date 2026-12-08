/**
 * HS2-BMZV1D: the machine server's start phase as the bridge's supervision reports it, for the launch
 * screen. The bridge keeps one tracker; `superviseServer` reports each phase, and the launch screen
 * long-polls it with a revision cursor (never fixed-interval polling). Constructing a tracker starts
 * no timers; `watch` arms one only while a request is waiting.
 */

/** `idle` before any supervision, `ready` once a healthy server answered, `failed` when a start gave
 * up. The others name what supervision is waiting for. */
export type ServerStartPhase = 'idle' | 'finding' | 'starting' | 'joining' | 'connecting' | 'ready' | 'failed';

export const SERVER_START_PHASES: readonly ServerStartPhase[] = [
  'idle',
  'finding',
  'starting',
  'joining',
  'connecting',
  'ready',
  'failed',
];

export interface ServerStartSnapshot {
  /** Increases by one with each phase change; pass it back as `after` to wait for the next. */
  revision: number;
  phase: ServerStartPhase;
}

/** The longest a watch waits before answering with the unchanged phase. */
export const MAX_SERVER_START_WAIT_MS = 25_000;

export class ServerStartStatus {
  #revision = 0;
  #phase: ServerStartPhase = 'idle';
  readonly #waiters = new Set<() => void>();

  /** Record a phase; repeating the current phase changes nothing and wakes no watcher. */
  readonly report = (phase: ServerStartPhase): void => {
    if (phase === this.#phase) return;
    this.#phase = phase;
    this.#revision += 1;
    for (const wake of [...this.#waiters]) wake();
  };

  snapshot(): ServerStartSnapshot {
    return { revision: this.#revision, phase: this.#phase };
  }

  /** Answer at once unless `after` names the current revision; otherwise when the phase changes, the
   * wait ends, or `signal` aborts. */
  watch(after: number | undefined, waitMs: number, signal?: AbortSignal): Promise<ServerStartSnapshot> {
    if (after !== this.#revision || signal?.aborted || waitMs <= 0) return Promise.resolve(this.snapshot());
    return new Promise((resolve) => {
      const done = () => {
        clearTimeout(timer);
        this.#waiters.delete(done);
        signal?.removeEventListener('abort', done);
        resolve(this.snapshot());
      };
      const timer = setTimeout(done, Math.min(waitMs, MAX_SERVER_START_WAIT_MS));
      this.#waiters.add(done);
      signal?.addEventListener('abort', done, { once: true });
    });
  }

  /** Watchers currently waiting; for tests. */
  get waiting(): number {
    return this.#waiters.size;
  }
}

/** Parse the route's `after` and `wait_ms` query values; a message for invalid input. */
export function parseServerStartQuery(
  after: string | undefined,
  waitMs: string | undefined,
): { after: number | undefined; waitMs: number } | string {
  const cursor = after === undefined ? undefined : Number(after);
  if (cursor !== undefined && (!Number.isSafeInteger(cursor) || cursor < 0))
    return 'after must be a non-negative integer revision.';
  const wait = waitMs === undefined ? 0 : Number(waitMs);
  if (!Number.isSafeInteger(wait) || wait < 0) return 'wait_ms must be a non-negative integer.';
  return { after: cursor, waitMs: Math.min(wait, MAX_SERVER_START_WAIT_MS) };
}
