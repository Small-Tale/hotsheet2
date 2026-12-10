import { describe, expect, it } from 'vitest';

import {
  RealtimeChannel,
  type RealtimeChannelOptions,
  RealtimeIncompatibleError,
  type RealtimeSocket,
  type RealtimeStatus,
} from './realtime-channel';
import { parsePollReply, parseServerMessage, RealtimeCursor, topicMatches } from './realtime-protocol';

/** A scripted WebSocket with the browser's shape. */
class FakeSocket implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  readonly sent: unknown[] = [];
  closed = false;
  send(data: string) {
    this.sent.push(JSON.parse(data));
  }
  close() {
    this.closed = true;
    this.readyState = 3;
  }
  open() {
    this.readyState = 1;
    this.onopen?.({} as Event);
  }
  receive(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) } as MessageEvent);
  }
  drop() {
    this.readyState = 3;
    this.onclose?.({} as CloseEvent);
  }
}

const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

/** A channel whose sockets, polls, delays and timers the test drives. */
function harness(overrides: Partial<RealtimeChannelOptions> = {}) {
  const sockets: FakeSocket[] = [],
    polls: {
      query: URLSearchParams;
      signal: AbortSignal;
      resolve: (body: unknown) => void;
      reject: (e: unknown) => void;
    }[] = [],
    delays: number[] = [],
    timers = new Map<number, { callback: () => void; ms: number }>(),
    statuses: RealtimeStatus[] = [];
  let nextTimer = 1;
  let release: (() => void) | undefined;
  const channel = new RealtimeChannel({
    channel: 'host',
    openSocket: () => {
      const socket = new FakeSocket();
      sockets.push(socket);
      return socket;
    },
    poll: (_channel, query, signal) =>
      new Promise((resolve, reject) => {
        polls.push({ query, signal, resolve, reject });
        signal.addEventListener(
          'abort',
          () => {
            reject(new DOMException('aborted', 'AbortError'));
          },
          { once: true },
        );
      }),
    // Backoff waits complete when the test releases them.
    delay: (ms, signal) =>
      new Promise((resolve) => {
        delays.push(ms);
        release = resolve;
        signal.addEventListener(
          'abort',
          () => {
            resolve();
          },
          { once: true },
        );
      }),
    setTimer: (callback, ms) => {
      timers.set(nextTimer, { callback, ms });
      return nextTimer++;
    },
    clearTimer: (timer) => timers.delete(timer),
    ...overrides,
  });
  channel.onStatus((status) => statuses.push(status));
  return {
    channel,
    sockets,
    polls,
    delays,
    timers,
    statuses,
    releaseDelay: async () => {
      release?.();
      await tick();
    },
  };
}

const welcome = (seq = 0, epoch = 'E1') => ({ type: 'welcome', protocol: 1, epoch, seq, heartbeat_ms: 20_000 });

describe('realtime protocol (HS2-78H260)', () => {
  it('validates every server message and poll reply shape', () => {
    expect(parseServerMessage(JSON.stringify(welcome(3)))).toEqual(welcome(3));
    expect(parseServerMessage('{"type":"event","seq":2,"topic":"t","data":null}')).toEqual({
      type: 'event',
      seq: 2,
      topic: 't',
      data: null,
    });
    for (const bad of [
      'nope',
      '[]',
      '{"type":"event","seq":-1,"topic":"t","data":1}',
      '{"type":"latest","topic":"t"}',
      '{"type":"x"}',
    ])
      expect(parseServerMessage(bad), bad).toBeUndefined();
    expect(parsePollReply({ protocol: 1, epoch: 'E', seq: 0, reset: false, events: [], latest: [] })).toBeDefined();
    expect(parsePollReply({ protocol: 1, epoch: 'E', seq: 0, reset: false, events: [{}], latest: [] })).toBeUndefined();
  });

  it('matches exact topics and trailing prefix patterns like the server', () => {
    expect(topicMatches('cpu', 'cpu')).toBe(true);
    expect(topicMatches('cpu', 'cpu2')).toBe(false);
    expect(topicMatches('checkout:a/*', 'checkout:a/tickets')).toBe(true);
    expect(topicMatches('*', 'anything')).toBe(true);
  });

  it('keeps a resume cursor across welcome, events, heartbeats and resets', () => {
    const cursor = new RealtimeCursor();
    expect(JSON.parse(cursor.hello(['a']))).toMatchObject({ protocol: 1, resume: null, topics: ['a'] });
    cursor.welcome('E1', 5);
    expect(cursor.acceptEvent(5)).toBe(false);
    expect(cursor.acceptEvent(6)).toBe(true);
    // A resumed welcome keeps the cursor: the resent messages are numbered up to its seq.
    cursor.welcome('E1', 9);
    expect(cursor.seq).toBe(6);
    expect(cursor.acceptEvent(7)).toBe(true);
    cursor.advance(9);
    cursor.advance(3);
    expect(cursor.seq).toBe(9);
    expect(cursor.acceptLatest('cpu', 2)).toBe(true);
    expect(cursor.acceptLatest('cpu', 2)).toBe(false);
    expect(cursor.pollQuery(['cpu'], 100).toString()).toBe(
      'protocol=1&epoch=E1&after=9&topic=cpu&seen=2%3Acpu&wait_ms=100',
    );
    cursor.forget('cpu', []);
    expect(cursor.seen.size).toBe(0);
    cursor.acceptLatest('host/a', 1);
    cursor.forget('host/*', ['host/a']);
    expect(cursor.seen.get('host/a')).toBe(1);
    cursor.reset('E2', 1);
    expect([cursor.epoch, cursor.seq, cursor.seen.size]).toEqual(['E2', 1, 0]);
  });
});

describe('RealtimeChannel (HS2-78H260)', () => {
  it('holds no connection, timer or request while nothing is subscribed', async () => {
    const { channel, sockets, polls, timers, statuses } = harness();
    await tick();
    expect([sockets.length, polls.length, timers.size, channel.status]).toEqual([0, 0, 0, 'idle']);
    const stop = channel.subscribe('cpu', {});
    stop();
    await tick();
    expect(sockets[0].closed).toBe(true);
    expect(channel.status).toBe('idle');
    expect(timers.size).toBe(0);
    expect(statuses).toEqual(['connecting', 'idle']);
  });

  it('says hello, delivers events and latest values, and sends subscription changes', async () => {
    const { channel, sockets } = harness();
    const events: unknown[] = [],
      latest: unknown[] = [];
    const stopCpu = channel.subscribe('cpu', { onLatest: (value) => latest.push(value.data) });
    channel.subscribe('jobs/*', { onEvent: (event) => events.push(event.data) });
    const socket = sockets[0];
    socket.open();
    expect(socket.sent[0]).toEqual({ type: 'hello', protocol: 1, resume: null, topics: ['cpu', 'jobs/*'], seen: {} });
    socket.receive(welcome());
    expect(channel.status).toBe('open');
    socket.receive({ type: 'latest', topic: 'cpu', version: 4, data: 40 });
    socket.receive({ type: 'latest', topic: 'cpu', version: 3, data: 30 });
    socket.receive({ type: 'event', seq: 1, topic: 'jobs/a', data: 'a1' });
    socket.receive({ type: 'event', seq: 1, topic: 'jobs/a', data: 'repeat' });
    socket.receive({ type: 'event', seq: 2, topic: 'other', data: 'not mine' });
    expect(latest).toEqual([40]);
    expect(events).toEqual(['a1']);
    // A second subscriber to a followed topic sends nothing; the first new topic and the last removal do.
    channel.subscribe('cpu', {});
    channel.subscribe('memory', {});
    stopCpu();
    expect(socket.sent.slice(1)).toEqual([{ type: 'subscribe', topics: ['memory'] }]);
  });

  it('HS2-4CTS4B sends the subscription changes made between hello and welcome once welcomed', async () => {
    const { channel, sockets } = harness();
    const events: unknown[] = [];
    const stopA = channel.subscribe('store:A', {});
    const socket = sockets[0];
    socket.open();
    expect(socket.sent).toEqual([{ type: 'hello', protocol: 1, resume: null, topics: ['store:A'], seen: {} }]);
    // During the handshake: a new topic and a dropped one. Nothing is sent before the welcome.
    channel.subscribe('store:B', { onEvent: (event) => events.push(event.data) });
    stopA();
    expect(socket.sent).toHaveLength(1);
    socket.receive(welcome());
    expect(socket.sent.slice(1)).toEqual([
      { type: 'subscribe', topics: ['store:B'] },
      { type: 'unsubscribe', topics: ['store:A'] },
    ]);
    // The topic is followed: its must-deliver events reach the subscriber.
    socket.receive({ type: 'event', seq: 1, topic: 'store:B', data: 'b1' });
    expect(events).toEqual(['b1']);
    // A handshake with no change in between sends nothing extra.
    const quiet = harness();
    quiet.channel.subscribe('store:C', {});
    quiet.sockets[0].open();
    quiet.sockets[0].receive(welcome());
    expect(quiet.sockets[0].sent).toHaveLength(1);
  });

  it('reconnects with bounded backoff and resumes from its cursor', async () => {
    const { channel, sockets, delays, releaseDelay } = harness();
    const events: unknown[] = [];
    channel.subscribe('t', { onEvent: (event) => events.push(event.seq) });
    sockets[0].open();
    sockets[0].receive(welcome(4));
    sockets[0].receive({ type: 'event', seq: 5, topic: 't', data: null });
    sockets[0].drop();
    await tick();
    expect(channel.status).toBe('connecting');
    expect(delays).toEqual([1_000]);
    await releaseDelay();
    sockets[1].open();
    expect(sockets[1].sent[0]).toMatchObject({ resume: { epoch: 'E1', after: 5 } });
    // The resumed welcome names the end; the resent messages follow.
    sockets[1].receive(welcome(7));
    sockets[1].receive({ type: 'event', seq: 6, topic: 't', data: null });
    sockets[1].receive({ type: 'event', seq: 7, topic: 't', data: null });
    expect(events).toEqual([5, 6, 7]);
    // Unanswered attempts double the wait up to the cap.
    sockets[1].drop();
    await tick();
    await releaseDelay();
    sockets[2].drop();
    await tick();
    expect(delays).toEqual([1_000, 1_000, 1_000]);
    await releaseDelay();
    sockets[3].open();
    sockets[3].drop();
    await tick();
    expect(delays.at(-1)).toBe(2_000);
  });

  it('tells subscribers to re-read on a reset', async () => {
    const { channel, sockets } = harness();
    let resets = 0;
    channel.subscribe('t', { onReset: () => (resets += 1) });
    sockets[0].open();
    sockets[0].receive(welcome(1));
    sockets[0].receive({ type: 'reset', epoch: 'E2', seq: 9 });
    expect(resets).toBe(1);
    expect([channel.cursor.epoch, channel.cursor.seq]).toEqual(['E2', 9]);
  });

  it('closes a socket that misses two heartbeats and reconnects', async () => {
    const { channel, sockets, timers, delays } = harness();
    channel.subscribe('t', {});
    sockets[0].open();
    sockets[0].receive(welcome());
    const [[, liveness]] = [...timers];
    expect(liveness.ms).toBe(45_000);
    sockets[0].receive({ type: 'heartbeat', seq: 3 });
    expect(channel.cursor.seq).toBe(3);
    const [[, renewed]] = [...timers];
    renewed.callback();
    await tick();
    expect(sockets[0].closed).toBe(true);
    expect(delays).toEqual([1_000]);
    expect(timers.size).toBe(0);
  });

  it('stops on an incompatible protocol and stays stopped', async () => {
    const { channel, sockets } = harness();
    channel.subscribe('t', {});
    sockets[0].open();
    sockets[0].receive({ type: 'incompatible', protocol: 2 });
    await tick();
    expect(channel.status).toBe('incompatible');
    channel.subscribe('u', {});
    await tick();
    expect(sockets).toHaveLength(1);
  });

  it('falls back to the long poll only after the socket cannot connect, with the same semantics', async () => {
    const { channel, sockets, polls, releaseDelay } = harness();
    const latest: unknown[] = [],
      events: unknown[] = [];
    channel.subscribe('cpu', {
      onLatest: (value) => latest.push(value.data),
      onEvent: (event) => events.push(event.data),
    });
    sockets[0].drop();
    await tick();
    await releaseDelay();
    sockets[1].drop();
    await tick();
    await releaseDelay();
    expect(sockets).toHaveLength(2);
    expect(polls).toHaveLength(1);
    expect(polls[0].query.toString()).toBe('protocol=1&topic=cpu&wait_ms=25000');
    polls[0].resolve({
      protocol: 1,
      epoch: 'E1',
      seq: 2,
      reset: false,
      events: [],
      latest: [{ topic: 'cpu', version: 1, data: 10 }],
    });
    await tick();
    expect(channel.status).toBe('polling');
    expect(latest).toEqual([10]);
    expect(polls[1].query.toString()).toBe('protocol=1&epoch=E1&after=2&topic=cpu&seen=1%3Acpu&wait_ms=25000');
    // A subscription change reissues the waiting poll with the new topics.
    channel.subscribe('jobs', {});
    await tick();
    expect(polls[1].signal.aborted).toBe(true);
    expect(polls[2].query.getAll('topic')).toEqual(['cpu', 'jobs']);
    polls[2].resolve({
      protocol: 1,
      epoch: 'E1',
      seq: 3,
      reset: false,
      events: [{ seq: 3, topic: 'cpu', data: 'e' }],
      latest: [],
    });
    await tick();
    expect(events).toEqual(['e']);
    polls[3].reject(new RealtimeIncompatibleError('409'));
    await tick();
    expect(channel.status).toBe('incompatible');
  });
});
