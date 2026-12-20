import { describe, expect, it } from 'vitest';

import { followHostConversation, isHostConversationKind, parseHostConversationEvent } from './host-conversation';
import { followHostPermissions } from './host-permissions';
import {
  REALTIME_CONNECTION_LOST,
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

  it('asks a resumed poll session not to wait, so a reconnect is known at once (HS2-XJ0KD6)', async () => {
    const { channel, pollAt, polls, delays, releaseDelay } = harness({ socketFailuresBeforePoll: 0 });
    const statuses: RealtimeStatus[] = [];
    channel.onStatus((status) => statuses.push(status));
    channel.subscribe('cpu', {});
    // A first session without a cursor long polls as before.
    expect(pollAt(0).query.get('wait_ms')).toBe('25000');
    pollAt(0).resolve({ protocol: 1, epoch: 'E1', seq: 4, reset: false, events: [], latest: [] });
    await tick();
    expect(pollAt(1).query.get('wait_ms')).toBe('25000');
    // The server goes away: each retry of the resumed cursor is a zero-wait poll.
    pollAt(1).reject(new Error('503'));
    await tick();
    expect(delays).toHaveLength(1);
    await releaseDelay();
    expect(pollAt(2).query.get('wait_ms')).toBe('0');
    pollAt(2).reject(new Error('503'));
    await tick();
    await releaseDelay();
    expect(pollAt(3).query.toString()).toBe('protocol=1&epoch=E1&after=4&topic=cpu&wait_ms=0');
    statuses.length = 0;
    // The server is back: the prompt reply reports the channel live, then it long polls again.
    pollAt(3).resolve({ protocol: 1, epoch: 'E1', seq: 4, reset: false, events: [], latest: [] });
    await tick();
    expect(statuses).toContain('polling');
    expect(pollAt(4).query.get('wait_ms')).toBe('25000');
    expect(polls).toHaveLength(5);
    expect(delays).toHaveLength(2);
  });
});

describe('checkout scope (HS2-44YMZ1)', () => {
  it('takes the checkout scope from each welcome and poll reply, and rejects a malformed one', async () => {
    const { channel, socketAt, pollAt, releaseDelay } = harness({ channel: 'tickets' });
    const seen: (string | undefined)[] = [];
    channel.subscribe('store:*', { onEvent: () => seen.push(channel.checkoutScope) });
    expect(channel.checkoutScope).toBeUndefined();
    socketAt(0).open();
    socketAt(0).receive({ ...welcome(), checkout_scope: 'checkout-a' });
    expect(channel.checkoutScope).toBe('checkout-a');
    socketAt(0).receive({ type: 'event', seq: 1, topic: 'store:S1', data: 'one' });
    expect(seen).toEqual(['checkout-a']);
    expect(parseServerMessage(JSON.stringify({ ...welcome(), checkout_scope: 7 }))).toBeUndefined();
    expect(
      parsePollReply({ protocol: 1, epoch: 'E', seq: 0, reset: false, events: [], latest: [], checkout_scope: 7 }),
    ).toBeUndefined();

    // The poll fallback names its scope too, before it hands over the reply's events.
    socketAt(0).drop();
    await tick();
    await releaseDelay();
    socketAt(1).drop();
    await tick();
    await releaseDelay();
    socketAt(2).drop();
    await tick();
    await releaseDelay();
    pollAt(0).resolve({
      protocol: 1,
      epoch: 'E1',
      seq: 2,
      reset: false,
      events: [{ seq: 2, topic: 'store:S1', data: 'two' }],
      latest: [],
      checkout_scope: 'checkout-b',
    });
    await tick();
    expect(channel.status).toBe('polling');
    expect(seen).toEqual(['checkout-a', 'checkout-b']);
    // An unscoped reply clears it.
    pollAt(1).resolve({ protocol: 1, epoch: 'E1', seq: 2, reset: false, events: [], latest: [] });
    await tick();
    expect(channel.checkoutScope).toBeUndefined();
  });
});

describe('a listener that drops the last topic on welcome (HS2-44YMZ1)', () => {
  it('closes the socket without sending on it again', () => {
    const { channel, socketAt } = harness({ channel: 'tickets' });
    const unfollow = channel.subscribe('store:*', {});
    channel.onStatus((status) => {
      if (status === 'open') unfollow();
    });
    const socket = socketAt(0);
    // A browser throws on a send to a closing or closed socket (WebKit: InvalidStateError).
    const send = socket.send.bind(socket);
    socket.send = (data: string) => {
      if (socket.readyState !== 1) throw new Error('WebSocket is already in CLOSING or CLOSED state.');
      send(data);
    };
    socket.open();
    expect(() => {
      socket.receive({ ...welcome(), checkout_scope: undefined });
    }).not.toThrow();
    expect(socket.closed).toBe(true);
    expect(channel.status).toBe('idle');
    expect(socket.sent).toEqual([expect.objectContaining({ type: 'hello', topics: ['store:*'] })]);
  });
});

describe('host conversation stream (HS2-5Z8HY5)', () => {
  const turn = (cursor: number, type: string, content?: string) => ({
    kind: 'turn_event',
    store: 'S1',
    id: 'chat-1',
    slug: 'fake',
    cursor,
    turn: { connection_id: 'chat-1', turn_id: 't1', event: { type, ...(content ? { content } : {}) } },
  });
  const activity = (cursor: number) => ({
    kind: 'activity',
    store: 'S1',
    id: 'act-1',
    slug: '',
    cursor,
    activity: { id: 'act-1', session: 'chat-1' },
  });

  it('hands over each conversation event alone, in sequence order, and resends after a reconnect', async () => {
    const witness = harness();
    const applied: unknown[] = [];
    let resets = 0;
    const conversation = followHostConversation(
      witness.channel,
      (response) => applied.push(response),
      () => resets++,
    );
    // Until the host channel is reached, the legacy stream keeps the conversation kinds.
    expect(conversation.owns()).toBe(false);
    const first = witness.socketAt(0);
    first.open();
    expect(first.sent).toEqual([{ type: 'hello', protocol: 1, topics: ['store:*'], resume: null, seen: {} }]);
    first.receive(welcome());
    expect(conversation.owns()).toBe(true);
    const push = (socket: FakeSocket, seq: number, data: unknown) => {
      socket.receive({ type: 'event', topic: 'store:S1', seq, data });
    };
    push(first, 1, turn(10, 'output', 'one'));
    // Other host kinds on the same topic, and malformed frames, are not conversation events.
    push(first, 2, { kind: 'announce', store: 'S1', id: '', slug: '', cursor: 11 });
    push(first, 3, { ...turn(12, 'output'), turn: undefined });
    push(first, 4, { ...activity(13), cursor: 0 });
    push(first, 5, activity(14));
    first.drop();
    await tick();
    // A dropped connection keeps the host channel in charge: the resend covers the gap.
    expect(conversation.owns()).toBe(true);
    await witness.releaseDelay();

    const resumed = witness.socketAt(1);
    resumed.open();
    expect(resumed.sent[0]).toMatchObject({ resume: { epoch: 'E1', after: 5 }, topics: ['store:*'] });
    resumed.receive(welcome(7));
    // The server resends from the cursor: a repeat is dropped, the missed events arrive in order.
    push(resumed, 5, activity(14));
    push(resumed, 6, turn(15, 'done'));
    push(resumed, 7, turn(16, 'output', 'after done'));
    // A server that names its change ring's epoch keys the event by it.
    push(resumed, 8, { ...turn(17, 'output', 'ring'), epoch: 'RING1' });
    expect(applied).toEqual([
      { cursor: 10, epoch: 'rt:E1', events: [turn(10, 'output', 'one')], overflow: false },
      { cursor: 14, epoch: 'rt:E1', events: [activity(14)], overflow: false },
      { cursor: 15, epoch: 'rt:E1', events: [turn(15, 'done')], overflow: false },
      { cursor: 16, epoch: 'rt:E1', events: [turn(16, 'output', 'after done')], overflow: false },
      { cursor: 17, epoch: 'RING1', events: [{ ...turn(17, 'output', 'ring'), epoch: 'RING1' }], overflow: false },
    ]);
    expect(resets).toBe(0);
    resumed.receive({ type: 'reset', epoch: 'E2', seq: 0 });
    expect(resets).toBe(1);
    conversation.stop();
    expect(resumed.closed).toBe(true);
  });

  it('gives the conversation kinds back to the legacy stream on an incompatible server', async () => {
    const witness = harness();
    const conversation = followHostConversation(
      witness.channel,
      () => undefined,
      () => undefined,
    );
    witness.socketAt(0).open();
    witness.socketAt(0).receive(welcome());
    expect(conversation.owns()).toBe(true);
    witness.socketAt(0).receive({ type: 'incompatible', protocol: 2 });
    await tick();
    expect(witness.channel.status).toBe('incompatible');
    expect(conversation.owns()).toBe(false);
    conversation.stop();
  });

  it('accepts only well-formed conversation kinds', () => {
    expect(isHostConversationKind('turn_event')).toBe(true);
    expect(isHostConversationKind('activity')).toBe(true);
    expect(isHostConversationKind('permission_asked')).toBe(false);
    expect(parseHostConversationEvent(turn(1, 'output', 'x'))).toEqual(turn(1, 'output', 'x'));
    expect(parseHostConversationEvent(activity(2))).toEqual(activity(2));
    for (const malformed of [
      null,
      { ...turn(1, 'output'), store: 3 },
      { ...turn(1, 'output'), id: 3 },
      { ...turn(1, 'output'), cursor: 1.5 },
      { ...turn(1, 'output'), turn: { event: 'output' } },
      { ...activity(2), activity: { id: 4 } },
      { ...activity(2), kind: 'notification' },
    ])
      expect(parseHostConversationEvent(malformed)).toBeUndefined();
  });
});

describe('machine-wide permission events (HS2-5Z8HY5)', () => {
  it('routes every identity once the host advertises it, and keeps the exact owner deduplicated', async () => {
    const witness = harness();
    const exact: unknown[] = [];
    const machine: unknown[] = [];
    let resyncs = 0;
    const permissions = followHostPermissions(
      witness.channel,
      (nudge) => exact.push(nudge),
      () => resyncs++,
      (nudge) => machine.push(nudge),
    );
    const socket = witness.socketAt(0);
    socket.open();
    expect(socket.sent[0]).toMatchObject({ topics: ['permissions', 'machine_permissions'] });
    // An older host advertises only the exact topic: the legacy stream keeps routing.
    socket.receive({ ...welcome(), available_topics: ['permissions'] });
    expect(permissions.machineSupported()).toBe(false);
    socket.receive({
      type: 'event',
      topic: 'machine_permissions',
      seq: 1,
      data: { kind: 'permission_asked', id: '1', cursor: 5, store: 'alias' },
    });
    expect(machine).toEqual([]);
    socket.drop();
    await tick();
    await witness.releaseDelay();

    const current = witness.socketAt(1);
    current.open();
    current.receive({ ...welcome(1), available_topics: ['permissions', 'machine_permissions'] });
    expect(permissions.machineSupported()).toBe(true);
    const asked = { kind: 'permission_asked', id: '7', cursor: 20 };
    current.receive({ type: 'event', topic: 'permissions', seq: 2, data: asked });
    current.receive({
      type: 'event',
      topic: 'machine_permissions',
      seq: 3,
      data: { ...asked, store: 'checkout:a' },
    });
    current.receive({
      type: 'event',
      topic: 'machine_permissions',
      seq: 4,
      data: { kind: 'permission_resolved', id: '8', cursor: 21, store: 'alias', message: 'allow:once' },
    });
    // Malformed: no identity, or an unknown kind.
    current.receive({ type: 'event', topic: 'machine_permissions', seq: 5, data: { ...asked, cursor: 22 } });
    current.receive({
      type: 'event',
      topic: 'machine_permissions',
      seq: 6,
      data: { kind: 'notification', id: '9', cursor: 23, store: 'alias' },
    });
    expect(exact).toEqual([asked]);
    expect(machine).toEqual([
      { ...asked, store: 'checkout:a' },
      { kind: 'permission_resolved', id: '8', cursor: 21, store: 'alias', message: 'allow:once' },
    ]);
    // The exact owner's copy of the same change cursor is already taken.
    expect(permissions.acceptLegacy({ ...asked, store: 'checkout:a' } as never)).toBe(false);
    expect(resyncs).toBe(2);
    permissions.stop();
    expect(current.closed).toBe(true);
  });

  it('never claims machine support without a machine handler', () => {
    const witness = harness();
    const permissions = followHostPermissions(
      witness.channel,
      () => undefined,
      () => undefined,
    );
    witness.socketAt(0).open();
    witness.socketAt(0).receive({ ...welcome(), available_topics: ['permissions', 'machine_permissions'] });
    expect(witness.socketAt(0).sent[0]).toMatchObject({ topics: ['permissions'] });
    expect(permissions.machineSupported()).toBe(false);
    permissions.stop();
  });
});

describe('stream lifecycle hooks (HS2-00JF6R)', () => {
  it('reports each ended or failed connection, with the long poll error when there is one', async () => {
    const { channel, socketAt, pollAt, releaseDelay } = harness();
    const failures: unknown[] = [];
    channel.onFailure((reason) => failures.push(reason instanceof Error ? reason.message : reason));
    channel.subscribe('t', {});
    socketAt(0).open();
    socketAt(0).receive(welcome());
    // A welcomed socket that drops is a failure.
    socketAt(0).drop();
    await tick();
    expect(failures).toEqual([REALTIME_CONNECTION_LOST]);
    await releaseDelay();
    // Two refused sockets, then the long poll's own error names the cause.
    socketAt(1).drop();
    await tick();
    await releaseDelay();
    socketAt(2).drop();
    await tick();
    await releaseDelay();
    expect(failures).toEqual([REALTIME_CONNECTION_LOST, REALTIME_CONNECTION_LOST, REALTIME_CONNECTION_LOST]);
    pollAt(0).reject(new Error('Project session is not open.'));
    await tick();
    expect(failures.at(-1)).toBe('Project session is not open.');
    await releaseDelay();
    pollAt(1).resolve({ nope: true });
    await tick();
    expect(failures.at(-1)).toBe('The real-time channel sent a reply this client cannot read.');
    // Stopping reports nothing.
    const before = failures.length;
    channel.close();
    await tick();
    expect(failures).toHaveLength(before);
  });

  it('does not report a protocol mismatch as a connection failure', async () => {
    const { channel, socketAt } = harness();
    const failures: unknown[] = [];
    channel.onFailure((reason) => failures.push(reason));
    channel.subscribe('t', {});
    socketAt(0).open();
    socketAt(0).receive({ type: 'incompatible', protocol: 2 });
    await tick();
    expect(channel.status).toBe('incompatible');
    expect(failures).toEqual([]);
  });

  it('wakes a backoff early and starts it over, and ignores a wake while connected', async () => {
    const { channel, sockets, socketAt, delays } = harness();
    channel.subscribe('t', {});
    // A wake with nothing to cut short does nothing.
    channel.wake();
    await tick();
    expect(sockets).toHaveLength(1);
    socketAt(0).drop();
    await tick();
    expect(delays).toEqual([1_000]);
    expect(sockets).toHaveLength(1);
    channel.wake();
    await tick();
    expect(sockets).toHaveLength(2);
    // Opened but never welcomed: still a failure, without counting toward the long-poll fallback.
    socketAt(1).open();
    socketAt(1).drop();
    await tick();
    channel.wake();
    await tick();
    // The woken backoff started over: without the wake the second failure would wait 2 s.
    expect(delays).toEqual([1_000, 1_000]);
    socketAt(2).open();
    socketAt(2).receive(welcome());
    channel.wake();
    await tick();
    expect(channel.status).toBe('open');
    expect(sockets).toHaveLength(3);
  });

  it('names the client build a welcome carries, and accepts a welcome without one', () => {
    const builds: string[] = [];
    const { channel, socketAt } = harness({ onClientBuild: (build) => builds.push(build) });
    channel.subscribe('t', {});
    socketAt(0).open();
    socketAt(0).receive({ ...welcome(), client_build: 'build-2' });
    expect(channel.status).toBe('open');
    expect(builds).toEqual(['build-2']);
    expect(parseServerMessage(JSON.stringify({ ...welcome(), client_build: 7 }))).toEqual(welcome());
  });
});

describe('change-ring watermark (HS2-X5ARXN)', () => {
  const ring = { epoch: 'R1', cursor: 7 };

  it('parses a named ring position and ignores an absent or malformed one', () => {
    expect(parseServerMessage(JSON.stringify({ ...welcome(), change_ring: ring }))).toEqual({
      ...welcome(),
      change_ring: ring,
    });
    for (const malformed of [{ epoch: 'R1' }, { epoch: '', cursor: 1 }, { epoch: 'R1', cursor: -1 }, 'R1:7'])
      expect(parseServerMessage(JSON.stringify({ ...welcome(), change_ring: malformed }))).toEqual(welcome());
    const reply = { protocol: 1, epoch: 'E', seq: 0, reset: false, events: [], latest: [] };
    expect(parsePollReply({ ...reply, change_ring: ring })).toEqual({ ...reply, change_ring: ring });
    expect(parsePollReply({ ...reply, change_ring: { cursor: 1 } })).toEqual(reply);
  });

  it('names the watermark only for topics the handshake covered, on the socket and the long poll', async () => {
    const { channel, socketAt, pollAt, releaseDelay } = harness({ channel: 'tickets' });
    channel.subscribe('store:*', {});
    expect(channel.changeRing('store:*')).toBeUndefined();
    socketAt(0).open();
    // A topic subscribed after hello is not covered by the welcome's position.
    channel.subscribe('orchestration_timeline', {});
    socketAt(0).receive({ ...welcome(3), checkout_scope: 'checkout-a', change_ring: ring });
    expect(channel.changeRing('store:*')).toEqual(ring);
    expect(channel.changeRing('store:S1')).toEqual(ring);
    expect(channel.changeRing('orchestration_timeline')).toBeUndefined();

    // An unscoped welcome names none, and a long-poll reply names its own for the topics it asked.
    socketAt(0).drop();
    await tick();
    await releaseDelay();
    socketAt(1).open();
    socketAt(1).receive(welcome(3));
    expect(channel.changeRing('store:*')).toBeUndefined();
    for (const index of [1, 2, 3]) {
      socketAt(index).drop();
      await tick();
      await releaseDelay();
    }
    pollAt(0).resolve({
      protocol: 1,
      epoch: 'E1',
      seq: 3,
      reset: false,
      events: [],
      latest: [],
      checkout_scope: 'checkout-a',
      change_ring: { epoch: 'R1', cursor: 9 },
    });
    await tick();
    expect(channel.status).toBe('polling');
    expect(channel.changeRing('store:*')).toEqual({ epoch: 'R1', cursor: 9 });
    expect(channel.changeRing('orchestration_timeline')).toEqual({ epoch: 'R1', cursor: 9 });
    // Closing forgets it.
    channel.close();
    expect(channel.changeRing('store:*')).toBeUndefined();
  });
});
