import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { SlotGrant } from './change-poll-slots';
import { type RealtimePollSlots, withRealtimePollSlots } from './realtime-poll-slots';

/** In-context slots: `capacity` holders, FIFO waiters, and cross-context contention the test raises. */
function fakeSlots(capacity: number) {
  let held = 0;
  const queue: Array<() => void> = [];
  const listeners = new Set<() => void>();
  const slots: RealtimePollSlots & { otherContextWaits(): void; contended: boolean } = {
    contended: false,
    otherContextWaits: () => {
      for (const listener of [...listeners]) listener();
    },
    onContention: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    run: async <T>(signal: AbortSignal, poll: (grant: SlotGrant) => Promise<T>): Promise<T> => {
      if (held >= capacity)
        await new Promise<void>((resolve, reject) => {
          const go = () => {
            resolve();
          };
          queue.push(go);
          signal.addEventListener('abort', () => {
            queue.splice(queue.indexOf(go), 1);
            reject(new DOMException('aborted', 'AbortError'));
          });
        });
      held += 1;
      try {
        return await poll({ contended: slots.contended });
      } finally {
        held -= 1;
        queue.shift()?.();
      }
    },
  };
  return slots;
}

/** A poll that resolves when the test answers it, or rejects when aborted. */
function fakePoll() {
  const calls: Array<{ wait: string | null; answer(value: unknown): void; aborted: () => boolean }> = [];
  const poll = vi.fn(
    (_channel: string, query: URLSearchParams, signal: AbortSignal) =>
      new Promise<unknown>((resolve, reject) => {
        calls.push({ wait: query.get('wait_ms'), answer: resolve, aborted: () => signal.aborted });
        signal.addEventListener('abort', () => {
          reject(new DOMException('aborted', 'AbortError'));
        });
      }),
  );
  return { poll, calls };
}

const query = (wait: number) => new URLSearchParams({ protocol: '1', epoch: 'E', after: '3', wait_ms: String(wait) });

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe('channel long polls in the shared direct-poll slots (HS2-BR87BQ)', () => {
  it('holds the whole window while nothing else waits', async () => {
    const slots = fakeSlots(4);
    const { poll, calls } = fakePoll();
    const slotted = withRealtimePollSlots(poll, slots);
    const reply = slotted('tickets', query(25_000), new AbortController().signal);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.map((call) => call.wait)).toEqual(['25000']);
    calls[0]!.answer({ ok: 1 });
    await expect(reply).resolves.toEqual({ ok: 1 });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(calls).toHaveLength(1);
  });

  it('caps the wait to one second when another poll is waiting', async () => {
    const slots = fakeSlots(4);
    slots.contended = true;
    const { poll, calls } = fakePoll();
    void withRealtimePollSlots(poll, slots)('host', query(25_000), new AbortController().signal);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls[0]!.wait).toBe('1000');
  });

  it('bounds a tab’s polls to the slots and rotates them: a held poll yields after its turn and is reissued', async () => {
    const slots = fakeSlots(2);
    const { poll, calls } = fakePoll();
    const slotted = withRealtimePollSlots(poll, slots);
    const replies = [0, 1, 2].map(() => slotted('tickets', query(25_000), new AbortController().signal));
    await vi.advanceTimersByTimeAsync(0);
    // Only two requests at once; the third waits without sending anything.
    expect(calls).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1_000);
    // Both holders yielded after their one-second turn; the waiter got a capped turn.
    expect(calls[0]!.aborted()).toBe(true);
    expect(calls[1]!.aborted()).toBe(true);
    expect(calls).toHaveLength(4);
    expect(calls[2]!.wait).toBe('1000');
    // An answer to a reissued poll reaches its caller; the yield never surfaced as a failure.
    for (let round = 0; round < 6; round += 1) {
      for (const call of calls) if (!call.aborted()) call.answer({ reissued: true });
      await vi.advanceTimersByTimeAsync(100);
    }
    await expect(Promise.all(replies)).resolves.toEqual([{ reissued: true }, { reissued: true }, { reissued: true }]);
  });

  it('yields to a poll waiting in another tab after the minimum turn', async () => {
    const slots = fakeSlots(4);
    const { poll, calls } = fakePoll();
    const reply = withRealtimePollSlots(poll, slots)('tickets', query(25_000), new AbortController().signal);
    await vi.advanceTimersByTimeAsync(400);
    slots.otherContextWaits();
    await vi.advanceTimersByTimeAsync(599);
    expect(calls[0]!.aborted()).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls[0]!.aborted()).toBe(true);
    expect(calls).toHaveLength(2);
    calls[1]!.answer('after-yield');
    await expect(reply).resolves.toBe('after-yield');
  });

  it('passes the caller’s abort through, waiting or holding', async () => {
    const slots = fakeSlots(1);
    const { poll, calls } = fakePoll();
    const slotted = withRealtimePollSlots(poll, slots);
    const holder = new AbortController(),
      waiter = new AbortController();
    const held = slotted('tickets', query(0), holder.signal);
    const waiting = slotted('tickets', query(0), waiter.signal);
    await vi.advanceTimersByTimeAsync(100);
    waiter.abort();
    await expect(waiting).rejects.toThrow('aborted');
    holder.abort();
    await expect(held).rejects.toThrow('aborted');
    expect(calls).toHaveLength(1);
  });
});
