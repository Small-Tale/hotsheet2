import { signal } from 'kerfjs';

import { errorText } from './json-value';
import { type ResponseParser, ServerResponseShapeError } from './server-response-parsers';

/**
 * The live CPU feed (HS2-CPFBWP, docs/host-health.md "Live CPU"): while a host CPU surface shows,
 * the client long-polls `GET /host-health/cpu?after=<seq>`. The server answers as soon as its fast
 * sampler has a newer frame (every two seconds), so the next request is paced by the server, never by a
 * client timer. A hidden host CPU surface issues no request.
 */
export type HostCpuStatus = 'live' | 'starting' | 'unavailable' | 'unsupported';

/** A logical core's kind from the host's CPU topology (HS2-MS8V19). */
export type HostCpuCoreKind = 'performance' | 'standard' | 'efficiency' | 'unknown';

/** The OS's name for each core kind (HS2-DZT1E2), such as `{ performance: 'Super' }` on an Apple M5 Pro. */
export type HostCpuCoreKindNames = Partial<Record<Exclude<HostCpuCoreKind, 'unknown'>, string>>;

export interface HostCpuFrame {
  seq: number;
  status: HostCpuStatus;
  sampled_at: string | null;
  busy_percent: number | null;
  /** Each logical core's busy percent over the interval, in OS order. */
  core_percent: number[];
  /**
   * Each core's kind, parallel to `core_percent` (HS2-MS8V19). Absent when the server cannot tell the cores
   * apart, from older servers, and on uniform machines.
   */
  core_kind?: HostCpuCoreKind[];
  /**
   * The OS's name for each kind in `core_kind` (HS2-DZT1E2). Absent when the OS names no tiers (Linux, older
   * servers), so the meter keeps the generic labels.
   */
  core_kind_names?: HostCpuCoreKindNames;
  interval_ms: number;
}

const STATUSES: readonly string[] = ['live', 'starting', 'unavailable', 'unsupported'];
const CORE_KINDS: readonly string[] = ['performance', 'standard', 'efficiency', 'unknown'];
const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const isKindNames = (value: unknown) =>
  isRecord(value) &&
  Object.entries(value).every(
    ([kind, name]) => kind !== 'unknown' && CORE_KINDS.includes(kind) && typeof name === 'string',
  );

export const parseHostCpuFrame: ResponseParser<HostCpuFrame> = (value) => {
  const ok =
    isRecord(value) &&
    Number.isSafeInteger(value.seq) &&
    (value.seq as number) >= 0 &&
    STATUSES.includes(value.status as string) &&
    (value.sampled_at === null || typeof value.sampled_at === 'string') &&
    (value.busy_percent === null || typeof value.busy_percent === 'number') &&
    Array.isArray(value.core_percent) &&
    value.core_percent.every((item) => typeof item === 'number') &&
    (value.core_kind === undefined ||
      (Array.isArray(value.core_kind) && value.core_kind.every((item) => CORE_KINDS.includes(item as string)))) &&
    (value.core_kind_names === undefined || isKindNames(value.core_kind_names)) &&
    typeof value.interval_ms === 'number';
  if (!ok) throw new ServerResponseShapeError('live CPU');
  return value as unknown as HostCpuFrame;
};

/**
 * A frame's per-core kinds when they describe its cores (HS2-MS8V19): the same count as `core_percent` and at
 * least one known kind. Anything else draws every core alike.
 */
export function frameCoreKinds(
  frame: Pick<HostCpuFrame, 'core_percent' | 'core_kind'> | undefined,
): HostCpuCoreKind[] | undefined {
  const kinds = frame?.core_kind;
  return kinds?.length && kinds.length === frame?.core_percent.length && kinds.some((kind) => kind !== 'unknown')
    ? kinds
    : undefined;
}

/**
 * The OS's names for a frame's core kinds (HS2-DZT1E2), only beside kinds that describe its cores and when it
 * names at least one tier. Anything else keeps the generic labels.
 */
export function frameCoreKindNames(
  frame: Pick<HostCpuFrame, 'core_percent' | 'core_kind' | 'core_kind_names'> | undefined,
): HostCpuCoreKindNames | undefined {
  const names = frame?.core_kind_names;
  return frameCoreKinds(frame) && names && Object.values(names).some((name) => name.trim() !== '') ? names : undefined;
}

export interface HostPollFeedState<Frame> {
  frame?: Frame;
  /** Set while the last request failed; the next attempt waits `retryMs`. */
  error?: string;
}

export type HostCpuFeedState = HostPollFeedState<HostCpuFrame>;

type Transport = { hostCpu: (after: number | undefined, signal: AbortSignal) => Promise<HostCpuFrame> };

export interface HostCpuFeedOptions {
  /** First retry delay after a failure; doubles to `maxRetryMs`. */
  retryMs?: number;
  maxRetryMs?: number;
  /** Injected for tests. */
  wait?: (ms: number, signal: AbortSignal) => Promise<void>;
}

const sleep = (ms: number, abort: AbortSignal) =>
  new Promise<void>((resolve) => {
    if (abort.aborted) {
      resolve();
      return;
    }
    const timer = globalThis.setTimeout(resolve, ms);
    abort.addEventListener(
      'abort',
      () => {
        globalThis.clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });

/**
 * One server's live CPU feed. `start()` runs the long-poll loop until `stop()`; failures back off
 * from `retryMs` to `maxRetryMs`, and an `unsupported` answer ends the loop, so a platform without a
 * per-core reader costs one request per start.
 */
export function createHostCpuFeed(transport: () => Transport, options: HostCpuFeedOptions = {}) {
  return createHostPollFeed((after, abort) => transport().hostCpu(after, abort), options);
}

/** A server-paced stream of snapshots sharing the host CPU cursor and availability semantics. */
export function createHostPollFeed<Frame extends { seq: number; status: HostCpuStatus }>(
  fetchFrame: (after: number | undefined, abort: AbortSignal) => Promise<Frame>,
  options: HostCpuFeedOptions = {},
) {
  const retryMs = options.retryMs ?? 1_000,
    maxRetryMs = options.maxRetryMs ?? 30_000,
    wait = options.wait ?? sleep;
  const state = signal<HostPollFeedState<Frame>>({});
  let controller: AbortController | undefined;

  async function loop(abort: AbortSignal) {
    // Read through a function: an await can abort the signal, which narrowing cannot see.
    const stopped = () => abort.aborted;
    let delay = retryMs;
    while (!stopped()) {
      try {
        const frame = await fetchFrame(state.peek().frame?.seq, abort);
        if (stopped()) return;
        state.value = { frame };
        if (frame.status === 'unsupported') return;
        // A reader failure answers at once; wait like any failure so it cannot spin.
        if (frame.status === 'unavailable') {
          await wait(delay, abort);
          delay = Math.min(delay * 2, maxRetryMs);
        } else {
          delay = retryMs;
        }
      } catch (reason) {
        if (stopped()) return;
        const error = errorText(reason);
        const current = state.peek();
        if (current.error !== error) state.value = { ...current, error };
        await wait(delay, abort);
        delay = Math.min(delay * 2, maxRetryMs);
      }
    }
  }

  /** Begin long-polling; a second start while running is a no-op. */
  function start() {
    if (controller) return;
    controller = new AbortController();
    void loop(controller.signal);
  }

  /** Stop polling and abort the request in flight. The last frame stays for the next start. */
  function stop() {
    controller?.abort();
    controller = undefined;
  }

  return { state, start, stop, running: () => controller !== undefined };
}

export type HostCpuFeed = ReturnType<typeof createHostCpuFeed>;
