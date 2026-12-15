import { describe, expect, it } from 'vitest';

import { followHostPermissions } from './host-permissions';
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

function requiredFixtureEntry<T>(entries: readonly T[], index: number, kind: string): T {
  const entry = entries[index];
  if (entry === undefined) throw new Error(`Missing ${kind} fixture at index ${index}`);
  return entry;
}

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
    socketAt: (index: number) => requiredFixtureEntry(sockets, index, 'socket'),
    pollAt: (index: number) => requiredFixtureEntry(polls, index, 'poll'),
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

describe('checkout permission events (HS2-5K3XFW)', () => {
  it('deduplicates overlapping legacy and host events, and resumes after an interrupted connection', async () => {
    const witness = harness();
    const applied: unknown[] = [];
    let resets = 0;
    const permissions = followHostPermissions(
      witness.channel,
      (nudge) => applied.push(nudge),
      () => resets++,
    );
    const first = witness.socketAt(0);
    first.open();
    expect(first.sent).toEqual([{ type: 'hello', protocol: 1, topics: ['permissions'], resume: null, seen: {} }]);
    first.receive(welcome());
    expect(permissions.isSupported()).toBe(false);
    first.drop();
    await tick();
    await witness.releaseDelay();

    const live = witness.socketAt(1);
    live.open();
    live.receive({ ...welcome(), available_topics: ['permissions'] });
    expect(permissions.isSupported()).toBe(true);
    expect(resets).toBe(1);
    const asked = { kind: 'permission_asked', id: '4', cursor: 70 };
    const resolved = { kind: 'permission_resolved', id: '4', cursor: 73, message: 'allow:chat' };
    const rules = { kind: 'permission_rules_changed', id: '', cursor: 74 };
    const push = (socket: FakeSocket, seq: number, data: unknown) => {
      socket.receive({ type: 'event', topic: 'permissions', seq, data });
    };

    expect(permissions.acceptLegacy(asked)).toBe(true);
    push(live, 1, asked);
    push(live, 2, resolved);
    expect(permissions.acceptLegacy(resolved)).toBe(false);
    expect(applied).toEqual([resolved]);
    live.drop();
    await tick();
    expect(permissions.acceptLegacy(rules)).toBe(true);
    await witness.releaseDelay();

    const resumed = witness.socketAt(2);
    resumed.open();
    expect(resumed.sent[0]).toMatchObject({ resume: { epoch: 'E1', after: 2 }, topics: ['permissions'] });
    resumed.receive({ ...welcome(3), available_topics: ['permissions'] });
    push(resumed, 3, rules);
    expect(applied).toEqual([resolved]);
    expect(resets).toBe(2);
    resumed.receive({ type: 'reset', epoch: 'E2', seq: 0 });
    push(resumed, 1, asked);
    expect(applied).toEqual([resolved, asked]);
    expect(resets).toBe(3);
    expect(topicMatches('*', 'permissions')).toBe(false);
    permissions.stop();
    expect(resumed.closed).toBe(true);
  });
});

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
    const { channel, sockets, socketAt, polls, timers, statuses } = harness();
    await tick();
    expect([sockets.length, polls.length, timers.size, channel.status]).toEqual([0, 0, 0, 'idle']);
    const stop = channel.subscribe('cpu', {});
    stop();
    await tick();
    expect(socketAt(0).closed).toBe(true);
    expect(channel.status).toBe('idle');
    expect(timers.size).toBe(0);
    expect(statuses).toEqual(['connecting', 'idle']);
  });

  it('HS2-5K3XFW distinguishes an old welcome from explicit capacity support after reconnect', async () => {
    const { channel, socketAt, releaseDelay } = harness();
    const topic = 'systems_capacity';
    const support: (boolean | undefined)[] = [];
    const values: unknown[] = [];
    const stopObserving = channel.onAvailableTopics(() => support.push(channel.topicAvailable(topic)));
    const stop = channel.subscribe(topic, { onLatest: (frame) => values.push(frame.data) });
    expect(channel.topicAvailable(topic)).toBeUndefined();
    socketAt(0).open();
    socketAt(0).receive(welcome());
    expect(support).toEqual([false]);
    socketAt(0).drop();
    await tick();
    await releaseDelay();
    socketAt(1).open();
    socketAt(1).receive({ ...welcome(), available_topics: [topic] });
    socketAt(1).receive({ type: 'latest', topic, version: 1, data: 'scoped' });
    expect(support).toEqual([false, true]);
    expect(values).toEqual(['scoped']);
    stop();
    expect(support).toEqual([false, true, undefined]);
    stopObserving();
  });

  it('says hello, delivers events and latest values, and sends subscription changes', async () => {
    const { channel, socketAt } = harness();
    const events: unknown[] = [],
      latest: unknown[] = [];
    const stopCpu = channel.subscribe('cpu', { onLatest: (value) => latest.push(value.data) });
    channel.subscribe('jobs/*', { onEvent: (event) => events.push(event.data) });
    const socket = socketAt(0);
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
    const { channel, socketAt } = harness();
    const events: unknown[] = [];
    const stopA = channel.subscribe('store:A', {});
    const socket = socketAt(0);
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
    quiet.socketAt(0).open();
    quiet.socketAt(0).receive(welcome());
    expect(quiet.socketAt(0).sent).toHaveLength(1);
  });

  it('reconnects with bounded backoff and resumes from its cursor', async () => {
    const { channel, socketAt, delays, releaseDelay } = harness();
    const events: unknown[] = [];
    channel.subscribe('t', { onEvent: (event) => events.push(event.seq) });
    socketAt(0).open();
    socketAt(0).receive(welcome(4));
    socketAt(0).receive({ type: 'event', seq: 5, topic: 't', data: null });
    socketAt(0).drop();
    await tick();
    expect(channel.status).toBe('connecting');
    expect(delays).toEqual([1_000]);
    await releaseDelay();
    socketAt(1).open();
    expect(socketAt(1).sent[0]).toMatchObject({ resume: { epoch: 'E1', after: 5 } });
    // The resumed welcome names the end; the resent messages follow.
    socketAt(1).receive(welcome(7));
    socketAt(1).receive({ type: 'event', seq: 6, topic: 't', data: null });
    socketAt(1).receive({ type: 'event', seq: 7, topic: 't', data: null });
    expect(events).toEqual([5, 6, 7]);
    // Unanswered attempts double the wait up to the cap.
    socketAt(1).drop();
    await tick();
    await releaseDelay();
    socketAt(2).drop();
    await tick();
    expect(delays).toEqual([1_000, 1_000, 1_000]);
    await releaseDelay();
    socketAt(3).open();
    socketAt(3).drop();
    await tick();
    expect(delays.at(-1)).toBe(2_000);
  });

  it('tells subscribers to re-read on a reset', async () => {
    const { channel, socketAt } = harness();
    let resets = 0;
    channel.subscribe('t', { onReset: () => (resets += 1) });
    socketAt(0).open();
    socketAt(0).receive(welcome(1));
    socketAt(0).receive({ type: 'reset', epoch: 'E2', seq: 9 });
    expect(resets).toBe(1);
    expect([channel.cursor.epoch, channel.cursor.seq]).toEqual(['E2', 9]);
  });

  it('closes a socket that misses two heartbeats and reconnects', async () => {
    const { channel, socketAt, timers, delays } = harness();
    channel.subscribe('t', {});
    socketAt(0).open();
    socketAt(0).receive(welcome());
    const liveness = requiredFixtureEntry([...timers.values()], 0, 'timer');
    expect(liveness.ms).toBe(45_000);
    socketAt(0).receive({ type: 'heartbeat', seq: 3 });
    expect(channel.cursor.seq).toBe(3);
    const renewed = requiredFixtureEntry([...timers.values()], 0, 'renewed timer');
    renewed.callback();
    await tick();
    expect(socketAt(0).closed).toBe(true);
    expect(delays).toEqual([1_000]);
    expect(timers.size).toBe(0);
  });

  it('stops on an incompatible protocol and stays stopped', async () => {
    const { channel, sockets, socketAt } = harness();
    channel.subscribe('t', {});
    socketAt(0).open();
    socketAt(0).receive({ type: 'incompatible', protocol: 2 });
    await tick();
    expect(channel.status).toBe('incompatible');
    channel.subscribe('u', {});
    await tick();
    expect(sockets).toHaveLength(1);
  });

  it('rejects a welcome for a different protocol before taking its cursor (HS2-WY8QZX)', async () => {
    const { channel, socketAt, delays } = harness();
    channel.subscribe('t', {});
    socketAt(0).open();
    socketAt(0).receive({ ...welcome(88, 'other'), protocol: 2 });
    await tick();
    expect(channel.status).toBe('incompatible');
    expect(socketAt(0).closed).toBe(true);
    expect(delays).toEqual([]);
  });

  it('stops after a shaped long-poll reply with a different protocol (HS2-WY8QZX)', async () => {
    const { channel, polls, pollAt, delays } = harness({ socketFailuresBeforePoll: 0 });
    channel.subscribe('cpu', {});
    pollAt(0).resolve({ protocol: 2, epoch: 'other', seq: 88, reset: false, events: [], latest: [] });
    await tick();
    expect(channel.status).toBe('incompatible');
    expect(polls).toHaveLength(1);
    expect(delays).toEqual([]);
  });

  it('only probes on a reconnect while demanded and clears only on a matching welcome (HS2-WY8QZX)', async () => {
    const { channel, sockets, socketAt, delays, timers } = harness();
    const unsubscribe = channel.subscribe('cpu', {});
    socketAt(0).open();
    socketAt(0).receive({ type: 'incompatible', protocol: 2 });
    await tick();
    channel.retryIncompatible();
    channel.retryIncompatible();
    expect(sockets).toHaveLength(2);
    expect([...timers.values()]).toHaveLength(1);
    for (const timer of timers.values()) timer.callback();
    await tick();
    expect(channel.status).toBe('incompatible');
    expect(delays).toEqual([]);
    channel.retryIncompatible();
    socketAt(2).open();
    socketAt(2).receive({ ...welcome(), protocol: 2 });
    await tick();
    expect(channel.status).toBe('incompatible');
    unsubscribe();
    const noReconnect = channel.subscribe('cpu', {});
    expect(sockets).toHaveLength(3);
    noReconnect();
    channel.retryIncompatible();
    expect(sockets).toHaveLength(3);
    const stop = channel.subscribe('cpu', {});
    expect(sockets).toHaveLength(4);
    socketAt(3).open();
    socketAt(3).receive(welcome(9, 'matching'));
    await tick();
    expect(channel.status).toBe('open');
    expect(delays).toEqual([]);
    stop();
    expect(timers.size).toBe(0);
  });

  it('preserves a pending reconnect when topic demand leaves during recovery (HS2-WY8QZX)', async () => {
    const { channel, sockets, socketAt, delays } = harness();
    const unsubscribe = channel.subscribe('cpu', {});
    socketAt(0).open();
    socketAt(0).receive({ type: 'incompatible', protocol: 2 });
    await tick();
    channel.retryIncompatible();
    expect(sockets).toHaveLength(2);

    unsubscribe();
    await tick();
    expect(socketAt(1).closed).toBe(true);
    expect(channel.status).toBe('incompatible');
    expect(sockets).toHaveLength(2);

    const stop = channel.subscribe('cpu', {});
    expect(sockets).toHaveLength(3);
    socketAt(2).open();
    socketAt(2).receive(welcome());
    await tick();
    expect(channel.status).toBe('open');
    expect(delays).toEqual([]);
    stop();
    expect(channel.status).toBe('idle');
  });

  it('checks a previously incompatible poll once before resuming ordinary long polling (HS2-WY8QZX)', async () => {
    const { channel, sockets, pollAt, delays } = harness({ socketFailuresBeforePoll: 0 });
    const stop = channel.subscribe('cpu', {});
    pollAt(0).reject(new RealtimeIncompatibleError('409'));
    await tick();
    channel.retryIncompatible();
    expect(pollAt(1).query.get('wait_ms')).toBe('0');
    pollAt(1).reject(new Error('temporarily unavailable'));
    await tick();
    expect(channel.status).toBe('incompatible');
    expect(delays).toEqual([]);
    channel.retryIncompatible();
    expect(pollAt(2).query.get('wait_ms')).toBe('0');
    pollAt(2).resolve({ protocol: 1, epoch: 'matching', seq: 9, reset: false, events: [], latest: [] });
    await tick();
    expect(channel.status).toBe('polling');
    expect(pollAt(3).query.get('wait_ms')).toBe('25000');
    expect(sockets).toHaveLength(0);
    stop();
    expect(pollAt(3).signal.aborted).toBe(true);
  });

  it('ignores a matching poll reply from canceled demand (HS2-WY8QZX)', async () => {
    const { channel, pollAt } = harness({ socketFailuresBeforePoll: 0 });
    const unsubscribe = channel.subscribe('cpu', {});
    pollAt(0).reject(new RealtimeIncompatibleError('409'));
    await tick();
    channel.retryIncompatible();

    const matching = { protocol: 1, epoch: 'matching', seq: 9, reset: false, events: [], latest: [] };
    pollAt(1).resolve(matching);
    unsubscribe();
    const stop = channel.subscribe('cpu', {});
    await tick();
    expect(pollAt(1).signal.aborted).toBe(true);
    expect(channel.status).toBe('connecting');
    expect(pollAt(2).query.get('after')).toBeNull();

    pollAt(2).resolve(matching);
    await tick();
    expect(channel.status).toBe('polling');
    stop();
  });

  it('falls back to the long poll only after the socket cannot connect, with the same semantics', async () => {
    const { channel, sockets, socketAt, polls, pollAt, releaseDelay } = harness();
    const latest: unknown[] = [],
      events: unknown[] = [];
    channel.subscribe('cpu', {
      onLatest: (value) => latest.push(value.data),
      onEvent: (event) => events.push(event.data),
    });
    socketAt(0).drop();
    await tick();
    await releaseDelay();
    socketAt(1).drop();
    await tick();
    await releaseDelay();
    expect(sockets).toHaveLength(2);
    expect(polls).toHaveLength(1);
    expect(pollAt(0).query.toString()).toBe('protocol=1&topic=cpu&wait_ms=25000');
    pollAt(0).resolve({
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
    expect(pollAt(1).query.toString()).toBe('protocol=1&epoch=E1&after=2&topic=cpu&seen=1%3Acpu&wait_ms=25000');
    // A subscription change reissues the waiting poll with the new topics.
    channel.subscribe('jobs', {});
    await tick();
    expect(pollAt(1).signal.aborted).toBe(true);
    expect(pollAt(2).query.getAll('topic')).toEqual(['cpu', 'jobs']);
    pollAt(2).resolve({
      protocol: 1,
      epoch: 'E1',
      seq: 3,
      reset: false,
      events: [{ seq: 3, topic: 'cpu', data: 'e' }],
      latest: [],
    });
    await tick();
    expect(events).toEqual(['e']);
    pollAt(3).reject(new RealtimeIncompatibleError('409'));
    await tick();
    expect(channel.status).toBe('incompatible');
  });
});
