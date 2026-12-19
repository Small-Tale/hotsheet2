import { afterEach, describe, expect, it, vi } from 'vitest';

import type { PollResponse } from './api';
import { CHANGE_MUX_MAX_POLLS } from './change-mux-bridge';
import {
  changeMuxTarget,
  type ChangePollFn,
  ChangePollMultiplexer,
  createChangePollMultiplexers,
  DIRECT_POLL_MAX_IN_FLIGHT,
  DIRECT_POLL_TIMEOUT_MS,
} from './change-poll-mux';
import type { SlotLeaseBus, SlotLeaseMessage } from './change-poll-slot-leases';
import { DirectPollSlots, type SlotGrant } from './change-poll-slots';
import type { ChangeEventKind } from './change-stream-protocol';
import { type ProjectChangeSink, runProjectChangePollTransport } from './project-change-poll';
import { isProjectSessionLost, PROJECT_SESSION_LOST_MESSAGE } from './project-session-recovery';
import { parsePollResponse } from './server-response-parsers';
import { defined } from './test-defined';

interface MuxCall {
  body: {
    version: number;
    client: string;
    polls: Array<{ project: string; client?: string; since?: number; timeout_ms: number }>;
  };
  signal: AbortSignal;
  respond(results: Array<{ project: string; client?: string; status?: number; body?: unknown }>): void;
  respondRaw(response: Response): void;
  fail(reason: unknown): void;
}

const page = (cursor: number, kinds: ChangeEventKind[] = []): PollResponse => ({
  cursor,
  overflow: false,
  events: kinds.map((kind, index) => ({ kind, store: 's', id: `t${index}`, slug: `T-${index}` })),
});

/** A fake bridge whose answers the test controls one request at a time. */
function fakeBridge() {
  const calls: MuxCall[] = [];
  const fetcher = vi.fn((_input: RequestInfo | URL, init?: RequestInit) => {
    const signal = init!.signal!;
    const body = JSON.parse(init!.body as string) as MuxCall['body'];
    return new Promise<Response>((resolve, reject) => {
      signal.addEventListener('abort', () => {
        const error = new Error('aborted');
        error.name = 'AbortError';
        reject(error);
      });
      calls.push({
        body,
        signal,
        respond: (results) => {
          resolve(
            Response.json({
              version: body.version,
              results: results.map((result) => ({
                project: result.project,
                ...(result.client === undefined ? {} : { client: result.client }),
                status: result.status ?? 200,
                body: result.body ?? page(1),
              })),
            }),
          );
        },
        respondRaw: resolve,
        fail: reject,
      });
    });
  });
  return { calls, fetcher: fetcher as unknown as typeof fetch };
}

const tick = (ms = 2) => new Promise((resolve) => setTimeout(resolve, ms));

function mux(fetcher: typeof fetch, extra: Partial<ConstructorParameters<typeof ChangePollMultiplexer>[0]> = {}) {
  return new ChangePollMultiplexer({
    endpoint: '/__hotsheet/change-mux/poll',
    clientId: 'tab-1',
    parse: parsePollResponse,
    fetch: fetcher,
    coalesceMs: 0,
    now: () => 0,
    crossContextSlots: false,
    ...extra,
  });
}

/** Slots that always report another context waiting, so direct polls rotate on the cap. */
const contendedSlots = {
  run: <T>(_signal: AbortSignal, poll: (grant: SlotGrant) => Promise<T>) => poll({ contended: true }),
  onContention: () => () => undefined,
};

const neverDirect: ChangePollFn = () => Promise.reject(new Error('direct poll used'));

const neverFetch = (() => Promise.reject(new Error('bridge used'))) as unknown as typeof fetch;

describe('ChangePollMultiplexer', () => {
  it('shares one request for two tabs on the same project and routes answers by client', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher, { sharedAcrossClients: true });
    const a = m.poll('same', neverDirect, 1, undefined, 25_000, 'tab-a');
    const b = m.poll('same', neverDirect, 2, undefined, 25_000, 'tab-b');
    await tick();
    expect(bridge.calls).toHaveLength(1);
    expect(bridge.calls[0]?.body).toMatchObject({
      version: 2,
      polls: [
        { project: 'same', client: 'tab-a', since: 1 },
        { project: 'same', client: 'tab-b', since: 2 },
      ],
    });
    defined(bridge.calls[0]).respond([
      { project: 'same', client: 'tab-b', body: page(3) },
      { project: 'same', client: 'tab-a', body: page(4) },
    ]);
    await expect(a).resolves.toEqual(page(4));
    await expect(b).resolves.toEqual(page(3));
  });

  it('keeps the other tab polling when one tab closes the same project', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher, { sharedAcrossClients: true });
    const closing = new AbortController();
    const a = m.poll('same', neverDirect, 1, closing.signal, 25_000, 'tab-a');
    const b = m.poll('same', neverDirect, 2, undefined, 25_000, 'tab-b');
    await tick();
    closing.abort();
    await expect(a).rejects.toMatchObject({ name: 'AbortError' });
    await tick();
    expect(bridge.calls[0]?.signal.aborted).toBe(true);
    expect(bridge.calls[1]?.body.polls).toEqual([{ project: 'same', client: 'tab-b', since: 2, timeout_ms: 25_000 }]);
    defined(bridge.calls[1]).respond([{ project: 'same', client: 'tab-b', body: page(3) }]);
    await expect(b).resolves.toEqual(page(3));
  });
  it('coalesces concurrent project polls into one request and fans results out by project', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 3, undefined, 25_000);
    const b = m.poll('b', neverDirect, undefined, undefined, 0);
    await tick();
    expect(bridge.calls).toHaveLength(1);
    expect(bridge.calls[0]?.body).toMatchObject({
      version: 1,
      client: 'tab-1',
      polls: [
        { project: 'a', since: 3 },
        { project: 'b', timeout_ms: 0 },
      ],
    });
    expect(bridge.calls[0]?.body.polls[1]).not.toHaveProperty('since');
    defined(bridge.calls[0]).respond([
      { project: 'a', body: page(4, ['updated']) },
      { project: 'b', body: page(9) },
    ]);
    await expect(a).resolves.toEqual(page(4, ['updated']));
    await expect(b).resolves.toEqual(page(9));
    expect(m.requests).toBe(1);
  });

  it('keeps unanswered projects pending and reissues them with their remaining deadline', async () => {
    const bridge = fakeBridge();
    let clock = 1_000;
    const m = mux(bridge.fetcher, { now: () => clock });
    const a = m.poll('a', neverDirect, 1, undefined, 25_000);
    void m.poll('b', neverDirect, 2, undefined, 25_000);
    await tick();
    clock += 10_000;
    defined(bridge.calls[0]).respond([{ project: 'a', body: page(2, ['created']) }]);
    await expect(a).resolves.toEqual(page(2, ['created']));
    await tick();
    expect(bridge.calls).toHaveLength(2);
    expect(bridge.calls[1]?.body.polls).toEqual([{ project: 'b', since: 2, timeout_ms: 15_000 }]);
    expect(m.waiting()).toEqual(['b']);
  });

  it('aborts and reissues the in-flight request when another project joins', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 1);
    await tick();
    const b = m.poll('b', neverDirect, 5);
    await tick();
    expect(bridge.calls).toHaveLength(2);
    expect(bridge.calls[0]?.signal.aborted).toBe(true);
    expect(bridge.calls[1]?.body.polls.map((poll) => poll.project)).toEqual(['a', 'b']);
    defined(bridge.calls[1]).respond([
      { project: 'a', body: page(2) },
      { project: 'b', body: page(6) },
    ]);
    await expect(a).resolves.toEqual(page(2));
    await expect(b).resolves.toEqual(page(6));
  });

  it('drops a project closed mid-flight without disturbing the others', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const closing = new AbortController();
    const a = m.poll('a', neverDirect, 1, closing.signal);
    const b = m.poll('b', neverDirect, 1);
    await tick();
    closing.abort();
    await expect(a).rejects.toMatchObject({ name: 'AbortError' });
    await tick();
    expect(bridge.calls[0]?.signal.aborted).toBe(true);
    expect(bridge.calls[1]?.body.polls.map((poll) => poll.project)).toEqual(['b']);
    defined(bridge.calls[1]).respond([{ project: 'b', body: page(3) }]);
    await expect(b).resolves.toEqual(page(3));
  });

  it('closing the only project cancels the request and sends nothing more', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const closing = new AbortController();
    const a = m.poll('a', neverDirect, 1, closing.signal);
    await tick();
    closing.abort();
    await expect(a).rejects.toMatchObject({ name: 'AbortError' });
    await tick(10);
    expect(bridge.calls).toHaveLength(1);
    expect(bridge.calls[0]?.signal.aborted).toBe(true);
  });

  it('an already-aborted poll never reaches the bridge', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const closed = new AbortController();
    closed.abort();
    await expect(m.poll('a', neverDirect, 1, closed.signal)).rejects.toMatchObject({ name: 'AbortError' });
    await tick();
    expect(bridge.calls).toHaveLength(0);
  });

  it('a newer poll for the same project supersedes the older one', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const first = m.poll('a', neverDirect, 1);
    const second = m.poll('a', neverDirect, 2);
    await expect(first).rejects.toThrow('Superseded');
    await tick();
    expect(bridge.calls[0]?.body.polls).toEqual([{ project: 'a', since: 2, timeout_ms: 25_000 }]);
    defined(bridge.calls[0]).respond([{ project: 'a', body: page(3) }]);
    await expect(second).resolves.toEqual(page(3));
  });

  it('rejects only the project whose upstream poll failed', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 1);
    const b = m.poll('b', neverDirect, 1);
    await tick();
    defined(bridge.calls[0]).respond([
      { project: 'a', status: 404, body: { error: 'Checkout not found.' } },
      { project: 'b', body: page(2) },
    ]);
    await expect(a).rejects.toThrow('Change poll failed with 404.');
    await expect(b).resolves.toEqual(page(2));
    expect(m.mode).toBe('mux');
  });

  it('names a project the restarted host holds no session for, so the page reopens it (HS2-6DPA11)', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 1);
    const b = m.poll('b', neverDirect, 1);
    const c = m.poll('c', neverDirect, 1);
    await tick();
    defined(bridge.calls[0]).respond([
      { project: 'a', status: 404, body: { error: PROJECT_SESSION_LOST_MESSAGE } },
      // Only a 404 means the session is gone; the same text on another status is an ordinary failure.
      { project: 'b', status: 502, body: { error: PROJECT_SESSION_LOST_MESSAGE } },
      { project: 'c', body: page(2) },
    ]);
    const lost = await a.catch((reason: unknown) => reason);
    expect(isProjectSessionLost(lost)).toBe(true);
    const failed = await b.catch((reason: unknown) => reason);
    expect(isProjectSessionLost(failed)).toBe(false);
    expect(failed).toEqual(new Error('Change poll failed with 502.'));
    await expect(c).resolves.toEqual(page(2));
    expect(m.mode).toBe('mux');
  });

  it('rejects a project whose answer is not a valid poll page', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 1);
    await tick();
    defined(bridge.calls[0]).respond([{ project: 'a', body: { cursor: 'nope' } }]);
    await expect(a).rejects.toThrow();
  });

  it('a failed request rejects every project it carried, and the next polls recover', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 1);
    const b = m.poll('b', neverDirect, 1);
    await tick();
    defined(bridge.calls[0]).fail(new TypeError('Failed to fetch'));
    await expect(a).rejects.toThrow('Failed to fetch');
    await expect(b).rejects.toThrow('Failed to fetch');
    await tick(10);
    expect(bridge.calls).toHaveLength(1);
    const retried = m.poll('a', neverDirect, 1);
    await tick();
    defined(bridge.calls[1]).respond([{ project: 'a', body: page(2) }]);
    await expect(retried).resolves.toEqual(page(2));
    expect(m.mode).toBe('mux');
  });

  it('a 5xx answer rejects the carried projects but keeps multiplexing', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const a = m.poll('a', neverDirect, 1);
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('upstream', { status: 503 }));
    await expect(a).rejects.toThrow('Change multiplex failed with 503.');
    expect(m.mode).toBe('mux');
  });

  it.each([404, 405, 400, 501])(
    'an older bridge answering %i switches every project to direct polls',
    async (status) => {
      const bridge = fakeBridge();
      const onModeChange = vi.fn();
      const m = mux(bridge.fetcher, { onModeChange });
      const direct = vi.fn((since?: number) => Promise.resolve(page((since ?? 0) + 10)));
      const a = m.poll('a', direct, 1);
      const b = m.poll('b', direct, 2);
      await tick();
      defined(bridge.calls[0]).respondRaw(new Response('Not Found', { status }));
      await expect(a).resolves.toEqual(page(11));
      await expect(b).resolves.toEqual(page(12));
      expect(m.mode).toBe('direct');
      expect(onModeChange).toHaveBeenCalledWith('direct', expect.stringContaining(String(status)));
      // Later polls go straight to the project, never back to the bridge.
      await expect(m.poll('a', direct, 11)).resolves.toEqual(page(21));
      await tick();
      expect(bridge.calls).toHaveLength(1);
    },
  );

  it.each([
    ['a non-multiplex JSON body', () => Response.json({ cursor: 0, events: [], overflow: false })],
    ['another wire version', () => Response.json({ version: 2, results: [] })],
    ['an empty result list', () => Response.json({ version: 1, results: [] })],
    ['invalid JSON', () => new Response('<html>', { status: 200 })],
  ])('%s switches to direct polls rather than looping', async (_name, response) => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const direct = vi.fn(() => Promise.resolve(page(7)));
    const a = m.poll('a', direct, 1);
    await tick();
    defined(bridge.calls[0]).respondRaw(response());
    await expect(a).resolves.toEqual(page(7));
    expect(m.mode).toBe('direct');
    await tick(10);
    expect(bridge.calls).toHaveLength(1);
  });

  it('ignores a late answer for a project that was superseded or closed', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const closing = new AbortController();
    void m.poll('a', neverDirect, 1, closing.signal).catch(() => undefined);
    const b = m.poll('b', neverDirect, 1);
    await tick();
    // The answer and the close race: the answer for the closed project must be dropped.
    defined(bridge.calls[0]).respond([
      { project: 'a', body: page(2) },
      { project: 'b', body: page(2) },
    ]);
    closing.abort();
    await expect(b).resolves.toEqual(page(2));
    expect(m.waiting()).toEqual([]);
  });

  it('switches to direct polls when more projects wait than one request may carry', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const direct = vi.fn(() => Promise.resolve(page(1)));
    const polls = Array.from({ length: CHANGE_MUX_MAX_POLLS + 1 }, (_, index) => m.poll(`p${index}`, direct, 0));
    await Promise.all(polls);
    expect(bridge.calls).toHaveLength(0);
    expect(m.mode).toBe('direct');
  });

  it('rotates direct fallback polls under the connection cap while preserving project order', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const directCalls: Array<{
      since?: number;
      signal?: AbortSignal;
      timeout?: number;
      resolve(page: PollResponse): void;
    }> = [];
    const direct: ChangePollFn = (since, signal, timeout) =>
      new Promise<PollResponse>((resolve) => {
        directCalls.push({ since, signal, timeout, resolve });
      });
    const polls = Array.from({ length: 8 }, (_, index) => m.poll(`p${index}`, direct, index));
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('missing', { status: 404 }));
    await tick();
    expect(directCalls).toHaveLength(DIRECT_POLL_MAX_IN_FLIGHT);
    expect(directCalls.map((call) => call.since)).toEqual([0, 1, 2, 3]);
    expect(directCalls.every((call) => call.timeout === DIRECT_POLL_TIMEOUT_MS)).toBe(true);
    for (const call of directCalls.slice(0, 4)) call.resolve(page((call.since ?? 0) + 1));
    await tick();
    expect(directCalls).toHaveLength(8);
    expect(directCalls.slice(4).map((call) => call.since)).toEqual([4, 5, 6, 7]);
    for (const call of directCalls.slice(4)) call.resolve(page((call.since ?? 0) + 1));
    await expect(Promise.all(polls)).resolves.toEqual(Array.from({ length: 8 }, (_, index) => page(index + 1)));
    expect(m.waiting()).toEqual([]);
  });

  it('removes an aborted queued direct poll and lets a fresh project refill its slot', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const calls: Array<{ since?: number; resolve(page: PollResponse): void }> = [];
    const direct: ChangePollFn = (since) => new Promise((resolve) => calls.push({ since, resolve }));
    const active = Array.from({ length: 4 }, (_, index) => m.poll(`p${index}`, direct, index));
    const closing = new AbortController();
    const queued = m.poll('closing', direct, 10, closing.signal);
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('missing', { status: 404 }));
    await tick();
    expect(calls).toHaveLength(4);
    closing.abort();
    await expect(queued).rejects.toMatchObject({ name: 'AbortError' });
    const refill = m.poll('refill', direct, 20);
    defined(calls[0]).resolve(page(1));
    await tick();
    expect(calls).toHaveLength(5);
    expect(calls[4]?.since).toBe(20);
    for (const call of calls.slice(1)) call.resolve(page((call.since ?? 0) + 1));
    await Promise.all([...active, refill]);
    expect(m.waiting()).toEqual([]);
  });

  it('aborts a superseded active direct poll and accepts the replacement', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const calls: Array<{ since?: number; signal?: AbortSignal; resolve(page: PollResponse): void }> = [];
    const direct: ChangePollFn = (since, signal) =>
      new Promise((resolve, reject) => {
        calls.push({ since, signal, resolve });
        signal?.addEventListener(
          'abort',
          () => {
            reject(new Error('aborted'));
          },
          { once: true },
        );
      });
    const first = m.poll('a', direct, 1);
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('missing', { status: 404 }));
    await tick();
    expect(calls).toHaveLength(1);
    const second = m.poll('a', direct, 2);
    await expect(first).rejects.toThrow('Superseded by a newer change poll.');
    expect(calls[0]?.signal?.aborted).toBe(true);
    await tick();
    expect(calls).toHaveLength(2);
    defined(calls[1]).resolve(page(3));
    await expect(second).resolves.toEqual(page(3));
    expect(m.waiting()).toEqual([]);
  });

  // HS2-AZ11V9: the 1 s rotation cap must not end the caller's long poll early.
  it('keeps a direct long poll open until its deadline across empty capped polls, then delivers an event', async () => {
    const bridge = fakeBridge();
    let clock = 0;
    // Another context waits for a slot, so this poll rotates on the cap.
    const m = mux(bridge.fetcher, { now: () => clock, directSlots: contendedSlots });
    const calls: Array<{ since?: number; timeout?: number; resolve(page: PollResponse): void }> = [];
    const direct: ChangePollFn = (since, _signal, timeout) =>
      new Promise((resolve) => calls.push({ since, timeout, resolve }));
    const poll = m.poll('a', direct, 4, undefined, 8_000);
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('missing', { status: 404 }));
    await tick();
    expect(calls).toHaveLength(1);
    expect(calls[0]?.timeout).toBe(DIRECT_POLL_TIMEOUT_MS);
    // The server held the capped poll for its whole second and found nothing.
    clock += DIRECT_POLL_TIMEOUT_MS;
    defined(calls[0]).resolve(page(4));
    await tick();
    expect(calls).toHaveLength(2);
    expect(calls[1]?.since).toBe(4);
    expect(m.waiting()).toHaveLength(1);
    // An event inside the caller's window is delivered at once.
    clock += 300;
    defined(calls[1]).resolve(page(5, ['terminal_halted']));
    await expect(poll).resolves.toEqual(page(5, ['terminal_halted']));
    expect(m.waiting()).toEqual([]);
  });

  it('resolves an empty direct page that returned well before its timeout, so it cannot loop', async () => {
    const bridge = fakeBridge();
    let clock = 0;
    const m = mux(bridge.fetcher, { now: () => clock });
    const calls: Array<{ resolve(page: PollResponse): void }> = [];
    const direct: ChangePollFn = () => new Promise((resolve) => calls.push({ resolve }));
    const poll = m.poll('a', direct, 4, undefined, 8_000);
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('missing', { status: 404 }));
    await tick();
    // An older server that ignores the timeout answers at once.
    clock += 20;
    defined(calls[0]).resolve(page(4));
    await expect(poll).resolves.toEqual(page(4));
    expect(calls).toHaveLength(1);
  });

  it('resolves an empty direct page once the caller deadline has passed', async () => {
    const bridge = fakeBridge();
    let clock = 0;
    const m = mux(bridge.fetcher, { now: () => clock });
    const calls: Array<{ timeout?: number; resolve(page: PollResponse): void }> = [];
    const direct: ChangePollFn = (_since, _signal, timeout) =>
      new Promise((resolve) => calls.push({ timeout, resolve }));
    const poll = m.poll('a', direct, 4, undefined, 1_500);
    await tick();
    defined(bridge.calls[0]).respondRaw(new Response('missing', { status: 404 }));
    await tick();
    clock += DIRECT_POLL_TIMEOUT_MS;
    defined(calls[0]).resolve(page(4));
    await tick();
    // The second capped poll asks only for the 500 ms the caller has left.
    expect(calls).toHaveLength(2);
    expect(calls[1]?.timeout).toBe(500);
    clock += 500;
    defined(calls[1]).resolve(page(4));
    await expect(poll).resolves.toEqual(page(4));
    expect(calls).toHaveLength(2);
  });

  it('an idle set of projects holds exactly one request per window', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    for (const project of ['a', 'b', 'c', 'd', 'e', 'f', 'g']) void m.poll(project, neverDirect, 1);
    await tick(20);
    expect(bridge.calls).toHaveLength(1);
    expect(bridge.calls[0]?.body.polls).toHaveLength(7);
  });
});

/**
 * HS2-EZN3NY: a fake `/ws/poll` that holds each request for its timeout (or until an event is
 * published) and answers with the events after `since`, on fake timers.
 */
function heldServer() {
  const calls: Array<{ project: string; since?: number; timeout: number; at: number }> = [];
  const waiters = new Set<() => void>();
  let cursor = 0;
  const log: Array<{ seq: number; project: string }> = [];
  const pageFor = (project: string, since: number): PollResponse => ({
    cursor,
    overflow: false,
    events: log
      .filter((event) => event.project === project && event.seq > since)
      .map((event) => ({ kind: 'updated', store: 's', id: `t${event.seq}`, slug: `T-${event.seq}` })),
  });
  const directFor =
    (project: string): ChangePollFn =>
    (since, signal, timeout = 25_000) => {
      calls.push({ project, ...(since === undefined ? {} : { since }), timeout, at: Date.now() });
      return new Promise<PollResponse>((resolve, reject) => {
        const from = since ?? cursor;
        const answer = () => {
          clearTimeout(timer);
          waiters.delete(check);
          resolve(pageFor(project, from));
        };
        const check = () => {
          if (pageFor(project, from).events.length) answer();
        };
        const timer = setTimeout(answer, timeout);
        waiters.add(check);
        signal?.addEventListener(
          'abort',
          () => {
            clearTimeout(timer);
            waiters.delete(check);
            const error = new Error('aborted');
            error.name = 'AbortError';
            reject(error);
          },
          { once: true },
        );
        check();
      });
    };
  const publish = (project: string) => {
    cursor += 1;
    log.push({ seq: cursor, project });
    for (const check of [...waiters]) check();
  };
  return { calls, directFor, publish };
}

/** Each project re-polls with its cursor as soon as its last poll answers, like the transport. */
function idleClients(m: ChangePollMultiplexer, server: ReturnType<typeof heldServer>, projects: string[]) {
  const stopped = { value: false };
  const received = new Map<string, number[]>();
  for (const project of projects) {
    received.set(project, []);
    void (async () => {
      let since = 0;
      while (!stopped.value) {
        try {
          const answer = await m.poll(project, server.directFor(project), since, undefined, 25_000);
          for (const event of answer.events) received.get(project)?.push(Number(event.id.slice(1)));
          since = answer.cursor;
        } catch {
          return;
        }
      }
    })();
  }
  return {
    stop: () => {
      stopped.value = true;
    },
    received,
  };
}

describe('direct fallback request rate (HS2-EZN3NY)', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  const directMux = (extra: Partial<ConstructorParameters<typeof ChangePollMultiplexer>[0]> = {}) =>
    mux(neverFetch, { directOnly: true, now: () => Date.now(), ...extra });

  it.each([
    [1, 3],
    [4, 12],
  ])('%i idle project(s) hold one request each per 25 s window over a minute', async (count, expected) => {
    vi.useFakeTimers();
    const server = heldServer();
    const clients = idleClients(
      directMux(),
      server,
      Array.from({ length: count }, (_, index) => `p${index}`),
    );
    await vi.advanceTimersByTimeAsync(59_999);
    clients.stop();
    // Windows start at 0, 25 and 50 s: one held request per project per window.
    expect(server.calls).toHaveLength(expected);
    expect(server.calls.every((call) => call.timeout === 25_000)).toBe(true);
  });

  it('more projects than slots rotate on the cap, bounded and fair', async () => {
    vi.useFakeTimers();
    const server = heldServer();
    const projects = ['p0', 'p1', 'p2', 'p3', 'p4'];
    const clients = idleClients(directMux(), server, projects);
    await vi.advanceTimersByTimeAsync(59_999);
    clients.stop();
    // Real contention keeps the bounded rotation: at most four requests a second in all,
    expect(server.calls.length).toBeLessThanOrEqual(DIRECT_POLL_MAX_IN_FLIGHT * 60 + projects.length);
    // and every project keeps getting turns.
    for (const project of projects)
      expect(server.calls.filter((call) => call.project === project).length).toBeGreaterThanOrEqual(30);
  });

  it('a project that joins while every slot is held gets a turn within the minimum hold', async () => {
    vi.useFakeTimers();
    const server = heldServer();
    const m = directMux();
    const t0 = Date.now();
    const held = idleClients(m, server, ['a', 'b', 'c', 'd']);
    await vi.advanceTimersByTimeAsync(200);
    expect(server.calls.map((call) => call.timeout)).toEqual(Array(4).fill(25_000));
    const joined = idleClients(m, server, ['late']);
    await vi.advanceTimersByTimeAsync(DIRECT_POLL_TIMEOUT_MS - 200 + 10);
    const late = server.calls.filter((call) => call.project === 'late');
    expect(late.length).toBeGreaterThanOrEqual(1);
    expect(defined(late[0]).at - t0).toBeLessThanOrEqual(DIRECT_POLL_TIMEOUT_MS + 10);
    // Preempted polls were reissued with their unchanged cursor, not rejected (five projects
    // share four slots, so one of them is still queued).
    await vi.advanceTimersByTimeAsync(DIRECT_POLL_TIMEOUT_MS);
    for (const project of ['a', 'b', 'c', 'd']) {
      const calls = server.calls.filter((call) => call.project === project);
      expect(calls.length).toBeGreaterThanOrEqual(2);
      expect(calls.every((call) => call.since === 0)).toBe(true);
    }
    // An event for a preempted project still reaches it through the cursor replay.
    server.publish('a');
    await vi.advanceTimersByTimeAsync(3 * DIRECT_POLL_TIMEOUT_MS);
    expect(held.received.get('a')).toEqual([1]);
    held.stop();
    joined.stop();
  });

  it('returns to full-window holds once the extra project leaves', async () => {
    vi.useFakeTimers();
    const server = heldServer();
    const m = directMux();
    const stay = idleClients(m, server, ['a', 'b', 'c', 'd']);
    const leaving = new AbortController();
    void m.poll('e', server.directFor('e'), 0, leaving.signal, 25_000).catch(() => undefined);
    await vi.advanceTimersByTimeAsync(5_000);
    leaving.abort();
    await vi.advanceTimersByTimeAsync(2 * DIRECT_POLL_TIMEOUT_MS);
    const before = server.calls.length;
    await vi.advanceTimersByTimeAsync(20_000);
    // Four projects, four slots: at most one more request each in the next 20 s.
    expect(server.calls.length - before).toBeLessThanOrEqual(4);
    expect(server.calls.at(-1)?.timeout).toBeGreaterThan(DIRECT_POLL_TIMEOUT_MS);
    stay.stop();
  });

  it('delivers an event that arrives mid-hold at once (HS2-AZ11V9)', async () => {
    vi.useFakeTimers();
    const server = heldServer();
    const clients = idleClients(directMux(), server, ['a']);
    await vi.advanceTimersByTimeAsync(7_000);
    server.publish('a');
    await vi.advanceTimersByTimeAsync(0);
    expect(clients.received.get('a')).toEqual([1]);
    expect(server.calls).toHaveLength(2);
    expect(server.calls[1]).toMatchObject({ since: 1, timeout: 25_000 });
    clients.stop();
  });

  it('a failed direct poll rejects so the transport backs off, and is not retried here', async () => {
    const m = directMux();
    const direct = vi.fn<ChangePollFn>(() => Promise.reject(new Error('offline')));
    await expect(m.poll('a', direct, 3, undefined, 25_000)).rejects.toThrow('offline');
    await tick(10);
    expect(direct).toHaveBeenCalledTimes(1);
    expect(m.waiting()).toEqual([]);
  });

  it('preempts a held poll when another context announces it is waiting for a slot', async () => {
    vi.useFakeTimers();
    const server = heldServer();
    let announce: () => void = () => undefined;
    let contended = false;
    const slots = {
      run: <T>(_signal: AbortSignal, poll: (grant: SlotGrant) => Promise<T>) => poll({ contended }),
      onContention: (listener: () => void) => {
        announce = listener;
        return () => undefined;
      },
    };
    const clients = idleClients(directMux({ directSlots: slots }), server, ['a']);
    await vi.advanceTimersByTimeAsync(300);
    expect(server.calls).toEqual([expect.objectContaining({ timeout: 25_000 })]);
    contended = true;
    announce();
    await vi.advanceTimersByTimeAsync(DIRECT_POLL_TIMEOUT_MS - 300 - 1);
    expect(server.calls).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(server.calls).toHaveLength(2);
    expect(server.calls[1]).toMatchObject({ since: 0, timeout: DIRECT_POLL_TIMEOUT_MS });
    clients.stop();
  });
});

/** An in-memory `BroadcastChannel` stand-in shared by the lease buses of several contexts. */
function leaseHub() {
  const members = new Set<{ owner: number; listener: (message: SlotLeaseMessage) => void }>();
  let next = 0;
  return (): SlotLeaseBus => {
    const owner = (next += 1);
    return {
      post: (message) => {
        const targets = [...members].filter((member) => member.owner !== owner);
        queueMicrotask(() => {
          for (const member of targets) member.listener(structuredClone(message));
        });
      },
      listen: (listener) => {
        const member = { owner, listener };
        members.add(member);
        return () => members.delete(member);
      },
    };
  };
}

describe('direct fallback without Web Locks (HS2-QS2P6B)', () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  const hosts = [
    ['absent', {}],
    ['refused', { locks: { request: () => Promise.reject(new DOMException('refused', 'SecurityError')) } }],
  ] as const;

  const leasedMux = (bus: SlotLeaseBus | null) =>
    mux(neverFetch, {
      directOnly: true,
      now: () => Date.now(),
      directSlots: new DirectPollSlots({ channel: null, leaseBus: bus }),
    });

  /** Wraps a held server so the test sees how many requests are open at once. */
  const concurrency = (server: ReturnType<typeof heldServer>) => {
    let open = 0;
    let max = 0;
    const directFor =
      (project: string): ChangePollFn =>
      (since, signal, timeout) => {
        open += 1;
        max = Math.max(max, open);
        return server
          .directFor(project)(since, signal, timeout)
          .finally(() => {
            open -= 1;
          });
      };
    return { directFor, max: () => max };
  };

  it.each(hosts)('with Web Locks %s, idle projects hold one long poll each per 25 s window', async (_label, host) => {
    vi.useFakeTimers();
    vi.stubGlobal('navigator', host);
    for (const [count, expected] of [
      [1, 3],
      [4, 12],
    ] as const) {
      const server = heldServer();
      const clients = idleClients(
        leasedMux(leaseHub()()),
        server,
        Array.from({ length: count }, (_, index) => `p${index}`),
      );
      await vi.advanceTimersByTimeAsync(59_999);
      clients.stop();
      // Windows start at about 0, 25 and 50 s: never the old 250 ms zero-wait loop.
      expect(server.calls).toHaveLength(expected);
      expect(server.calls.every((call) => call.timeout >= 24_900)).toBe(true);
      await vi.advanceTimersByTimeAsync(30_000);
    }
  });

  it('with no BroadcastChannel either, one idle project still long polls', async () => {
    vi.useFakeTimers();
    vi.stubGlobal('navigator', {});
    const server = heldServer();
    const clients = idleClients(leasedMux(null), server, ['a']);
    await vi.advanceTimersByTimeAsync(59_999);
    clients.stop();
    expect(server.calls).toHaveLength(3);
    expect(server.calls.every((call) => call.timeout === 25_000)).toBe(true);
  });

  it('two contexts stay within the four-connection cap and every project gets turns', async () => {
    vi.useFakeTimers();
    vi.stubGlobal('navigator', {});
    const hub = leaseHub();
    const server = heldServer();
    const watched = concurrency(server);
    const projects = [
      ['a0', 'a1', 'a2', 'a3'],
      ['b0', 'b1', 'b2', 'b3'],
    ];
    const contexts = projects.map((names) => {
      const m = leasedMux(hub());
      const stopped = { value: false };
      for (const project of names)
        void (async () => {
          let since = 0;
          while (!stopped.value) {
            try {
              since = (await m.poll(project, watched.directFor(project), since, undefined, 25_000)).cursor;
            } catch {
              return;
            }
          }
        })();
      return stopped;
    });
    await vi.advanceTimersByTimeAsync(59_999);
    for (const stopped of contexts) stopped.value = true;
    expect(watched.max()).toBe(DIRECT_POLL_MAX_IN_FLIGHT);
    // Contention rotates on the 1 s cap, bounded by four requests a second in all,
    expect(server.calls.length).toBeLessThanOrEqual(DIRECT_POLL_MAX_IN_FLIGHT * 60 + 8);
    // and no project is starved.
    for (const project of projects.flat())
      expect(server.calls.filter((call) => call.project === project).length).toBeGreaterThanOrEqual(10);
  });

  it('a preempted poll replays from its cursor, so an event mid-rotation still arrives', async () => {
    vi.useFakeTimers();
    vi.stubGlobal('navigator', {});
    const server = heldServer();
    const clients = idleClients(leasedMux(null), server, ['a', 'b']);
    await vi.advanceTimersByTimeAsync(5_000);
    server.publish('b');
    await vi.advanceTimersByTimeAsync(3 * DIRECT_POLL_TIMEOUT_MS);
    expect(clients.received.get('b')).toEqual([1]);
    // Every reissue before the event kept the unchanged cursor.
    expect(server.calls.filter((call) => call.project === 'a').every((call) => call.since === 0)).toBe(true);
    clients.stop();
  });

  it('a server outage backs off on the transport schedule, then resumes long polling', async () => {
    vi.useFakeTimers();
    vi.stubGlobal('navigator', {});
    const server = heldServer();
    let down = true;
    const calls: number[] = [];
    const direct: ChangePollFn = (since, signal, timeout) => {
      calls.push(Date.now());
      return down ? Promise.reject(new Error('offline')) : server.directFor('a')(since, signal, timeout);
    };
    const m = leasedMux(leaseHub()());
    const resyncs: string[] = [];
    const controller = new AbortController();
    runProjectChangePollTransport(
      {
        client: m.client('a', { pollEvents: direct }),
        sink: {
          resync: (reason) => {
            resyncs.push(reason);
            return Promise.resolve();
          },
          deliver: () => Promise.resolve(),
        },
        retryMs: 500,
        maxRetryMs: 30_000,
      },
      controller.signal,
    );
    await vi.advanceTimersByTimeAsync(60_000);
    // 0.5 + 1 + 2 + 4 + 8 + 16 + 30 s: a bounded exponential schedule, not a tight loop.
    expect(calls.length).toBeLessThanOrEqual(8);
    down = false;
    await vi.advanceTimersByTimeAsync(31_000);
    expect(resyncs).toEqual(['reconnect']);
    const before = server.calls.length;
    await vi.advanceTimersByTimeAsync(20_000);
    expect(server.calls.length - before).toBeLessThanOrEqual(1);
    controller.abort();
  });
});

describe('multiplexed transports', () => {
  it('two projects keep independent cursors, replay, and sinks over one shared request (HS2-WXNVAH)', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher, { now: () => 0 });
    const seen: Record<string, Array<[string, number]>> = { a: [], b: [] };
    const sink = (project: 'a' | 'b'): ProjectChangeSink => ({
      resync: (reason, cursor) => {
        defined(seen[project]).push([reason, cursor]);
        return Promise.resolve();
      },
      deliver: (response) => {
        defined(seen[project]).push(['deliver', response.cursor]);
        return Promise.resolve();
      },
    });
    const controller = new AbortController();
    for (const project of ['a', 'b'] as const)
      runProjectChangePollTransport(
        { client: m.client(project, { pollEvents: neverDirect }), sink: sink(project), retryMs: 1, maxRetryMs: 4 },
        controller.signal,
      );
    await vi.waitFor(() => {
      expect(bridge.calls).toHaveLength(1);
    });
    // Handshakes ride one request.
    expect(bridge.calls).toHaveLength(1);
    expect(bridge.calls[0]?.body.polls.map((poll) => [poll.project, poll.since])).toEqual([
      ['a', undefined],
      ['b', undefined],
    ]);
    defined(bridge.calls[0]).respond([
      { project: 'a', body: page(10) },
      { project: 'b', body: page(50) },
    ]);
    await vi.waitFor(() => {
      expect(bridge.calls.at(-1)?.body.polls).toEqual([
        { project: 'a', since: 10, timeout_ms: 25_000 },
        { project: 'b', since: 50, timeout_ms: 25_000 },
      ]);
    });
    const live = bridge.calls.at(-1)!;
    // An event for one project delivers there only; the other keeps waiting at its cursor.
    live.respond([{ project: 'b', body: page(51, ['updated']) }]);
    await vi.waitFor(() => {
      expect(seen.b).toEqual([
        ['initial', 50],
        ['deliver', 51],
      ]);
    });
    expect(seen.a).toEqual([['initial', 10]]);
    await vi.waitFor(() => {
      expect(bridge.calls.at(-1)?.body.polls).toEqual([
        { project: 'a', since: 10, timeout_ms: 25_000 },
        { project: 'b', since: 51, timeout_ms: 25_000 },
      ]);
    });
    const next = bridge.calls.at(-1)!;
    // A failed shared request makes both transports reconnect with a fresh handshake.
    next.fail(new TypeError('Failed to fetch'));
    await vi.waitFor(
      () => {
        expect(bridge.calls.at(-1)?.body.polls.map((poll) => poll.since)).toEqual([undefined, undefined]);
      },
      { timeout: 5000 },
    );
    const reconnect = bridge.calls.at(-1)!;
    reconnect.respond([
      { project: 'a', body: page(12) },
      { project: 'b', body: page(51) },
    ]);
    await vi.waitFor(() => {
      expect(seen.a?.slice(1)).toEqual([
        ['reconnect', 12],
        ['deliver', 12],
      ]);
    });
    controller.abort();
    await vi.waitFor(() => {
      expect(bridge.calls.at(-1)!.signal.aborted).toBe(true);
    });
  });
});

describe('helpers', () => {
  it('derives the multiplex endpoint and project from a bridge API path', () => {
    expect(changeMuxTarget('/__hotsheet/project-api/proj%2D1', '/__hotsheet/change-mux/poll')).toEqual({
      endpoint: '/__hotsheet/change-mux/poll',
      project: 'proj-1',
    });
    expect(changeMuxTarget('http://h:1/base/__hotsheet/project-api/p/', '/m')).toEqual({
      endpoint: 'http://h:1/base/m',
      project: 'p',
    });
    expect(changeMuxTarget('/api', '/m')).toBeUndefined();
    expect(changeMuxTarget('/__hotsheet/project-api/%E0%A4%A', '/m')).toBeUndefined();
  });

  it('shares one multiplexer per endpoint and client', () => {
    const multiplexerFor = createChangePollMultiplexers({ parse: parsePollResponse });
    expect(multiplexerFor('/m', 'tab')).toBe(multiplexerFor('/m', 'tab'));
    expect(multiplexerFor('/m', 'tab')).not.toBe(multiplexerFor('/m', 'other'));
    expect(multiplexerFor('/n', 'tab')).not.toBe(multiplexerFor('/m', 'tab'));
  });

  it('wraps a client without hiding its other members', async () => {
    const bridge = fakeBridge();
    const m = mux(bridge.fetcher);
    const direct = { pollEvents: neverDirect, changeWebSocketUrl: () => 'ws://x/ws/sync' };
    const wrapped = m.client('a', direct);
    expect(wrapped.changeWebSocketUrl()).toBe('ws://x/ws/sync');
    const polled = wrapped.pollEvents(4);
    await tick();
    expect(bridge.calls[0]?.body.polls[0]).toMatchObject({ project: 'a', since: 4 });
    defined(bridge.calls[0]).respond([{ project: 'a', body: page(5) }]);
    await expect(polled).resolves.toEqual(page(5));
  });
});
