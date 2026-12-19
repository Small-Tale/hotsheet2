/**
 * Channel long polls share the origin's direct-poll slots (HS2-BR87BQ, docs/40 §40.20).
 *
 * A channel falls back to its long poll only when its socket cannot connect, but then every channel of
 * every project in every tab holds one browser request. A tab following two projects already has six
 * (a tickets and a host channel each, plus Terminal control's terminal channels), the browser's whole
 * HTTP/1.1 budget per origin. The legacy change stream solved the same problem with four cross-context
 * slots (HS2-GDF4ZJ, `change-poll-slots.ts`); channel polls now take the same slots:
 *
 * - With no other poll waiting, a poll holds its slot for its whole `wait_ms`.
 * - Under contention its wait is capped at one second, and a held poll yields once it has had a
 *   one-second turn (HS2-EZN3NY). A yielded poll is reissued with the same query, so the channel's
 *   cursor is unchanged and the server resends anything it missed; the channel never sees the yield.
 *
 * Waiting for a slot sends nothing, and no timer runs while nothing is contended.
 */
import { DIRECT_POLL_TIMEOUT_MS } from './change-poll-mux';
import type { DirectPollSlots } from './change-poll-slots';
import type { RealtimeChannelOptions } from './realtime-channel';

type ChannelPoll = RealtimeChannelOptions['poll'];
export type RealtimePollSlots = Pick<DirectPollSlots, 'run' | 'onContention'>;

export interface RealtimePollSlotOptions {
  now?: () => number;
  setTimer?: (callback: () => void, ms: number) => unknown;
  clearTimer?: (timer: unknown) => void;
}

/** How long a poll waits for a slot before it counts as queued behind the held ones. */
const LOCAL_QUEUE_MS = 50;

/**
 * Polls of this context waiting for a slot. Another context's waiter announces itself through the
 * slots; a waiter here is counted here, so a held poll in the same tab also yields to it.
 */
const localWaiters = new WeakMap<RealtimePollSlots, { waiting: number; listeners: Set<() => void> }>();

/** `poll`, run in one of `slots` (see the module comment). */
export function withRealtimePollSlots(
  poll: ChannelPoll,
  slots: RealtimePollSlots,
  options: RealtimePollSlotOptions = {},
): ChannelPoll {
  const now = options.now ?? Date.now;
  const setTimer = options.setTimer ?? ((callback: () => void, ms: number) => globalThis.setTimeout(callback, ms));
  const clearTimer =
    options.clearTimer ??
    ((timer: unknown) => {
      globalThis.clearTimeout(timer as ReturnType<typeof globalThis.setTimeout>);
    });
  let local = localWaiters.get(slots);
  if (!local) localWaiters.set(slots, (local = { waiting: 0, listeners: new Set() }));
  const waiters = local;
  return async (channel, query, signal) => {
    for (;;) {
      const attempt = new AbortController();
      const forward = () => {
        attempt.abort();
      };
      if (signal.aborted) attempt.abort();
      else signal.addEventListener('abort', forward, { once: true });
      const yielded = { preempted: false };
      let timer: unknown, stopContention: (() => void) | undefined, stopLocal: (() => void) | undefined;
      // A poll not granted at once is queued behind held ones: count it, and tell holders here.
      const waiting = { queued: false, granted: false };
      const queuedTimer = setTimer(() => {
        if (waiting.granted) return;
        waiting.queued = true;
        waiters.waiting += 1;
        for (const listener of [...waiters.listeners]) listener();
      }, LOCAL_QUEUE_MS);
      const unqueue = () => {
        clearTimer(queuedTimer);
        waiting.granted = true;
        if (waiting.queued) waiters.waiting -= 1;
        waiting.queued = false;
      };
      try {
        return await slots.run(attempt.signal, (grant) => {
          // A poll that had to queue knows the slots are full, so it takes a capped turn too.
          const queued = waiting.queued;
          unqueue();
          const requested = Number(query.get('wait_ms') ?? '0');
          const contended = grant.contended || queued || waiters.waiting > 0;
          let wait = contended ? Math.min(requested, DIRECT_POLL_TIMEOUT_MS) : requested;
          if (grant.maxTimeoutMs !== undefined) wait = Math.min(wait, grant.maxTimeoutMs);
          let granted = query;
          if (wait !== requested) {
            granted = new URLSearchParams(query);
            granted.set('wait_ms', String(wait));
          }
          if (wait > DIRECT_POLL_TIMEOUT_MS) {
            // A held poll yields once it has had its minimum turn and another poll is waiting.
            const started = now();
            const contention = () => {
              if (yielded.preempted || timer !== undefined) return;
              const preempt = () => {
                timer = undefined;
                yielded.preempted = true;
                attempt.abort();
              };
              const remaining = started + DIRECT_POLL_TIMEOUT_MS - now();
              if (remaining <= 0) preempt();
              else timer = setTimer(preempt, remaining);
            };
            stopContention = slots.onContention(contention);
            waiters.listeners.add(contention);
            stopLocal = () => waiters.listeners.delete(contention);
          }
          return poll(channel, granted, attempt.signal);
        });
      } catch (reason) {
        if (yielded.preempted && !signal.aborted) continue;
        throw reason;
      } finally {
        unqueue();
        stopLocal?.();
        signal.removeEventListener('abort', forward);
        stopContention?.();
        if (timer !== undefined) clearTimer(timer);
      }
    }
  };
}
