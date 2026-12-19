import { describe, expect, it } from 'vitest';

import { createChangeStreamSharedHub } from './change-stream-shared-hub';
import type { RealtimeSocket } from './realtime-channel';
import { channelCloseEvent } from './realtime-channel-mux';
import {
  type ChannelRelayEvent,
  type ChannelRelayPort,
  createChannelRelayPort,
  createSharedChannelSockets,
  parseChannelRelayEvent,
  parseChannelRelayRequest,
} from './realtime-channel-relay';
import { channelSocketSharingMode, createChannelSocketSharing } from './realtime-channel-sharing';

const MUX = 'ws://host.test/__hotsheet/channel-mux/ws';
const PATH = '/__hotsheet/project-api/p1/rt/tickets/ws?client=tab-1';
const DIRECT = `ws://host.test${PATH}`;
const ROUTE = { muxUrl: MUX, path: PATH };

/** A socket the test drives: a mux virtual socket, a bridge socket or a direct socket. */
class FakeSocket implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  readonly sent: string[] = [];
  closed = false;
  private readonly listeners = new Map<string, Array<(event: never) => void>>();
  constructor(readonly url: string) {}
  addEventListener(type: string, listener: (event: never) => void): void {
    this.listeners.set(type, [...(this.listeners.get(type) ?? []), listener]);
  }
  private emit(type: string, event: unknown): void {
    for (const listener of this.listeners.get(type) ?? []) (listener as (value: unknown) => void)(event);
  }
  send(data: string): void {
    if (this.readyState !== 1) throw new Error('sent on a socket that is not open');
    this.sent.push(data);
  }
  close(): void {
    this.closed = true;
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.emit('close', { code: 1000 });
  }
  serverOpen(): void {
    this.readyState = 1;
    this.onopen?.(new Event('open'));
    this.emit('open', {});
  }
  serverSend(data: string): void {
    this.onmessage?.(new MessageEvent('message', { data }));
    this.emit('message', { data });
  }
  serverClose(code = 1006): void {
    this.readyState = 3;
    this.onclose?.(channelCloseEvent(code, ''));
    this.emit('close', { code });
  }
}

function track(socket: RealtimeSocket) {
  const events: string[] = [];
  socket.onopen = () => events.push('open');
  socket.onmessage = (event) => events.push(`message:${String(event.data)}`);
  socket.onclose = (event) => events.push(`close:${event.code}`);
  return events;
}

describe('channel relay messages (HS2-BR87BQ)', () => {
  it('validates page requests and worker events', () => {
    expect(
      parseChannelRelayRequest({ type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT }),
    ).toEqual({ type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT });
    expect(parseChannelRelayRequest({ type: 'channel-send', id: 1, data: 'x' })).toMatchObject({ data: 'x' });
    expect(parseChannelRelayRequest({ type: 'channel-close', id: 1 })).toEqual({ type: 'channel-close', id: 1 });
    for (const invalid of [
      { type: 'channel-open', id: 1, muxUrl: 'http://host.test/x', path: PATH, directUrl: DIRECT },
      { type: 'channel-open', id: 1, muxUrl: MUX, path: '/__hotsheet/project-api/p1/ws/sync', directUrl: DIRECT },
      { type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: 'nope' },
      { type: 'channel-send', id: 0, data: 'x' },
      { type: 'heartbeat' },
      { type: 'open', project: 'p1' },
    ])
      expect(parseChannelRelayRequest(invalid)).toBeUndefined();
    expect(parseChannelRelayEvent({ type: 'channel-closed', id: 2, code: 4001, reason: 'r' })).toEqual({
      type: 'channel-closed',
      id: 2,
      code: 4001,
      reason: 'r',
    });
    expect(parseChannelRelayEvent({ type: 'channel-message', id: 2 })).toBeUndefined();
    expect(parseChannelRelayEvent({ type: 'channel-opened', id: 2 })).toEqual({ type: 'channel-opened', id: 2 });
  });
});

describe('worker relay port (HS2-BR87BQ)', () => {
  function port() {
    const posted: ChannelRelayEvent[] = [];
    const opened: Array<{ path: string; socket: FakeSocket }> = [];
    const relay = createChannelRelayPort(
      (event) => posted.push(event),
      () => ({
        open: (path: string, directUrl: string) => {
          const socket = new FakeSocket(directUrl);
          opened.push({ path, socket });
          return socket;
        },
      }),
    );
    return { relay, posted, opened };
  }

  it('opens, feeds and closes the tab’s sockets on the shared multiplexer', () => {
    const { relay, posted, opened } = port();
    expect(relay.handle({ type: 'heartbeat' })).toBe(false);
    expect(relay.handle({ type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT })).toBe(true);
    expect(relay.handle({ type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT })).toBe(true);
    expect(opened).toHaveLength(1);
    const socket = opened[0]!.socket;
    // Never sent before the socket opens.
    relay.handle({ type: 'channel-send', id: 1, data: 'early' });
    socket.serverOpen();
    relay.handle({ type: 'channel-send', id: 1, data: 'hello' });
    expect(socket.sent).toEqual(['hello']);
    socket.serverSend('welcome');
    expect(posted).toEqual([
      { type: 'channel-opened', id: 1 },
      { type: 'channel-message', id: 1, data: 'welcome' },
    ]);
    relay.handle({ type: 'channel-close', id: 1 });
    expect(socket.closed).toBe(true);
    expect(relay.size).toBe(0);
    // A send or close for an unknown socket is consumed and ignored.
    expect(relay.handle({ type: 'channel-send', id: 1, data: 'late' })).toBe(true);
    expect(socket.sent).toEqual(['hello']);
  });

  it('reports a socket the mux ends and closes every socket on dispose', () => {
    const { relay, posted, opened } = port();
    relay.handle({ type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT });
    relay.handle({ type: 'channel-open', id: 2, muxUrl: MUX, path: PATH, directUrl: DIRECT });
    opened[0]!.socket.serverClose(4002);
    expect(posted).toEqual([{ type: 'channel-closed', id: 1, code: 4002 }]);
    relay.dispose();
    expect(opened[1]!.socket.closed).toBe(true);
    expect(posted).toHaveLength(1);
  });
});

/** A fake shared worker connection; `worker` answers like the hub. */
function fakeWorker() {
  const connections: Array<{
    sent: unknown[];
    deliver(data: unknown): void;
    fail(): void;
    closed: boolean;
  }> = [];
  const connect = (): ChannelRelayPort => {
    let onMessage: (data: unknown) => void = () => undefined;
    let onError: () => void = () => undefined;
    const connection = {
      sent: [] as unknown[],
      closed: false,
      deliver: (data: unknown) => {
        onMessage(data);
      },
      fail: () => {
        onError();
      },
    };
    connections.push(connection);
    return {
      postMessage: (message) => connection.sent.push(message),
      onMessage: (listener) => {
        onMessage = listener;
      },
      onError: (listener) => {
        onError = listener;
      },
      close: () => {
        connection.closed = true;
      },
    };
  };
  return { connections, connect };
}

function sharedHarness(connect: () => ChannelRelayPort | undefined) {
  let clock = 0;
  const timers: Array<{ callback: () => void; active: boolean }> = [];
  let pageHide: (() => void) | undefined;
  const fallbacks: string[] = [];
  const sockets = createSharedChannelSockets({
    connect,
    fallback: (_route, directUrl) => {
      fallbacks.push(directUrl);
      return new FakeSocket(directUrl);
    },
    now: () => clock,
    setInterval: (callback) => {
      const timer = { callback, active: true };
      timers.push(timer);
      return timer;
    },
    clearInterval: (timer) => {
      (timer as { active: boolean }).active = false;
    },
    onPageHide: (listener) => {
      pageHide = listener;
      return () => {
        pageHide = undefined;
      };
    },
    heartbeatIntervalMs: 20_000,
    idleMs: 90_000,
  });
  const tick = (ms: number) => {
    clock += ms;
    for (const timer of timers) if (timer.active) timer.callback();
  };
  return { sockets, tick, fallbacks, timers, hide: () => pageHide?.(), hasPageHide: () => pageHide !== undefined };
}

describe('page shared channel sockets (HS2-BR87BQ)', () => {
  it('relays a socket through the worker and holds nothing once the last socket closes', () => {
    const worker = fakeWorker();
    const { sockets, timers, hasPageHide } = sharedHarness(worker.connect);
    expect(worker.connections).toHaveLength(0);
    const socket = sockets.open(ROUTE, DIRECT);
    const events = track(socket);
    const [connection] = worker.connections;
    expect(connection!.sent).toEqual([
      { type: 'heartbeat' },
      { type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT },
    ]);
    socket.send('too early');
    connection!.deliver({ type: 'channel-opened', id: 1 });
    socket.send('hello');
    connection!.deliver({ type: 'channel-message', id: 1, data: 'welcome' });
    expect(events).toEqual(['open', 'message:welcome']);
    expect(connection!.sent.at(-1)).toEqual({ type: 'channel-send', id: 1, data: 'hello' });
    expect(hasPageHide()).toBe(true);
    socket.close();
    expect(connection!.sent.slice(-2)).toEqual([{ type: 'channel-close', id: 1 }, { type: 'dispose' }]);
    expect(connection!.closed).toBe(true);
    expect(sockets.connected).toBe(false);
    expect(timers.every((timer) => !timer.active)).toBe(true);
    expect(hasPageHide()).toBe(false);
  });

  it('ends a socket the worker reports closed, and lets go of the worker with the last one', () => {
    const worker = fakeWorker();
    const { sockets } = sharedHarness(worker.connect);
    const socket = sockets.open(ROUTE, DIRECT);
    const events = track(socket);
    worker.connections[0]!.deliver({ type: 'channel-closed', id: 1, code: 4004 });
    expect(events).toEqual(['close:4004']);
    expect(worker.connections[0]!.closed).toBe(true);
    sockets.open(ROUTE, DIRECT);
    expect(worker.connections).toHaveLength(2);
  });

  it('pings while sockets are open and treats a silent worker as crashed, reconnecting through a new one', () => {
    const worker = fakeWorker();
    const { sockets, tick } = sharedHarness(worker.connect);
    const a = sockets.open(ROUTE, DIRECT),
      b = sockets.open(ROUTE, DIRECT);
    const aEvents = track(a),
      bEvents = track(b);
    tick(20_000);
    expect(
      worker.connections[0]!.sent.filter((message) => (message as { type: string }).type === 'heartbeat'),
    ).toHaveLength(2);
    worker.connections[0]!.deliver({ type: 'heartbeat' });
    tick(60_000);
    expect(aEvents).toEqual([]);
    tick(40_000);
    expect(aEvents).toEqual(['close:1006']);
    expect(bEvents).toEqual(['close:1006']);
    expect(worker.connections[0]!.closed).toBe(true);
    // The channel reconnects: a new worker connection (a restarted worker) carries it.
    sockets.open(ROUTE, DIRECT);
    expect(worker.connections).toHaveLength(2);
  });

  it('falls back to the tab’s own sockets after repeated worker failures or without a worker', () => {
    const worker = fakeWorker();
    const { sockets, fallbacks } = sharedHarness(worker.connect);
    for (let attempt = 0; attempt < 3; attempt += 1) {
      sockets.open(ROUTE, DIRECT);
      worker.connections.at(-1)!.fail();
    }
    sockets.open(ROUTE, DIRECT);
    expect(worker.connections).toHaveLength(3);
    expect(fallbacks).toEqual([DIRECT]);

    const none = sharedHarness(() => undefined);
    none.sockets.open(ROUTE, DIRECT);
    none.sockets.open(ROUTE, DIRECT);
    expect(none.fallbacks).toEqual([DIRECT, DIRECT]);

    const throwing = sharedHarness(() => {
      throw new Error('module workers refused');
    });
    throwing.sockets.open(ROUTE, DIRECT);
    expect(throwing.fallbacks).toEqual([DIRECT]);
  });

  it('a worker that answers resets the failure count', () => {
    const worker = fakeWorker();
    const { sockets, fallbacks } = sharedHarness(worker.connect);
    for (let attempt = 0; attempt < 5; attempt += 1) {
      sockets.open(ROUTE, DIRECT);
      worker.connections.at(-1)!.deliver({ type: 'heartbeat' });
      worker.connections.at(-1)!.fail();
    }
    expect(fallbacks).toEqual([]);
  });

  it('tells the worker at once when the tab closes', () => {
    const worker = fakeWorker();
    const { sockets, hide } = sharedHarness(worker.connect);
    sockets.open(ROUTE, DIRECT);
    hide();
    expect(worker.connections[0]!.sent.at(-1)).toEqual({ type: 'dispose' });
    expect(worker.connections[0]!.closed).toBe(true);
  });
});

describe('SharedWorker hub channel relay (HS2-BR87BQ)', () => {
  /** A MessagePort-like pair end the hub drives. */
  function hubPort() {
    const received: unknown[] = [];
    let listener: ((event: MessageEvent) => void) | undefined;
    return {
      received,
      port: {
        postMessage: (message: unknown) => received.push(message),
        addEventListener: (_type: string, handler: (event: MessageEvent) => void) => {
          listener = handler;
        },
        start: () => undefined,
        close: () => undefined,
      } as unknown as MessagePort,
      send: (data: unknown) => listener?.(new MessageEvent('message', { data })),
    };
  }

  it('carries two tabs’ channel sockets on one bridge socket, and a closing tab ends only its own', () => {
    const opened: FakeSocket[] = [];
    let now = 0;
    const hub = createChangeStreamSharedHub({
      openWebSocket: (url) => {
        const socket = new FakeSocket(url);
        opened.push(socket);
        return socket as unknown as WebSocket;
      },
      now: () => now,
      idleMs: 90_000,
    });
    const tabA = hubPort(),
      tabB = hubPort();
    hub.connect(tabA.port);
    hub.connect(tabB.port);
    tabA.send({ type: 'channel-open', id: 1, muxUrl: MUX, path: PATH, directUrl: DIRECT });
    tabB.send({
      type: 'channel-open',
      id: 1,
      muxUrl: MUX,
      path: '/__hotsheet/project-api/p1/rt/tickets/ws?client=tab-2',
      directUrl: 'ws://host.test/__hotsheet/project-api/p1/rt/tickets/ws?client=tab-2',
    });
    // One browser socket to the web host's channel mux serves both tabs.
    expect(opened.map((socket) => socket.url)).toEqual([MUX]);
    const bridge = opened[0]!;
    bridge.serverOpen();
    const opens = bridge.sent.map((frame) => JSON.parse(frame) as { id: number; path: string });
    expect(opens.map((frame) => frame.path)).toEqual([PATH, '/__hotsheet/project-api/p1/rt/tickets/ws?client=tab-2']);
    const [first, second] = opens;
    bridge.serverSend(JSON.stringify({ version: 1, type: 'opened', id: first!.id }));
    bridge.serverSend(JSON.stringify({ version: 1, type: 'opened', id: second!.id }));
    bridge.serverSend(JSON.stringify({ version: 1, type: 'message', id: second!.id, data: 'for-b' }));
    expect(tabA.received).toEqual([{ type: 'channel-opened', id: 1 }]);
    expect(tabB.received).toEqual([
      { type: 'channel-opened', id: 1 },
      { type: 'channel-message', id: 1, data: 'for-b' },
    ]);
    // Tab A closes: only its virtual socket closes; the bridge socket stays for tab B.
    tabA.send({ type: 'dispose' });
    expect(JSON.parse(bridge.sent.at(-1)!)).toEqual({ version: 1, type: 'close', id: first!.id });
    expect(bridge.closed).toBe(false);
    bridge.serverSend(JSON.stringify({ version: 1, type: 'message', id: second!.id, data: 'still-live' }));
    expect(tabB.received.at(-1)).toEqual({ type: 'channel-message', id: 1, data: 'still-live' });
    // Tab B goes quiet past the idle window: the sweep ends its sockets and the bridge socket.
    now = 100_000;
    hub.sweep();
    expect(bridge.closed).toBe(true);
    expect(hub.portCount()).toBe(0);
  });
});

describe('channel socket sharing mode (HS2-BR87BQ)', () => {
  it('follows the legacy cross-tab adoption gate', () => {
    expect(channelSocketSharingMode(false, true, true)).toBe('off');
    expect(channelSocketSharingMode(true, true, true)).toBe('shared');
    expect(channelSocketSharingMode(true, false, true)).toBe('page');
    expect(channelSocketSharingMode(true, true, false)).toBe('page');
  });

  it('opens a direct socket when off or for a server reached without the bridge', () => {
    const opened: string[] = [];
    const openDirect = (url: string) => {
      opened.push(url);
      return new FakeSocket(url);
    };
    const off = createChannelSocketSharing({ mode: 'off', pageHref: () => 'http://host.test/', openDirect });
    off(DIRECT);
    const page = createChannelSocketSharing({
      mode: 'page',
      pageHref: () => 'http://host.test/',
      openDirect,
      openBridge: (url) => new FakeSocket(url),
    });
    page('ws://elsewhere.test/rt/tickets/ws');
    expect(opened).toEqual([DIRECT, 'ws://elsewhere.test/rt/tickets/ws']);
  });

  it('shares one bridge socket per tab in page mode and relays through the worker in shared mode', () => {
    const bridges: string[] = [];
    const openBridge = (url: string) => {
      bridges.push(url);
      return new FakeSocket(url);
    };
    const page = createChannelSocketSharing({
      mode: 'page',
      pageHref: () => 'http://host.test/',
      openBridge,
      openDirect: (url) => new FakeSocket(url),
    });
    page(DIRECT);
    page('ws://host.test/__hotsheet/project-api/p1/rt/host/ws');
    expect(bridges).toEqual([MUX]);

    const worker = fakeWorker();
    const shared = createChannelSocketSharing({
      mode: 'shared',
      pageHref: () => 'http://host.test/',
      connectSharedWorker: worker.connect,
      openBridge,
      openDirect: (url) => new FakeSocket(url),
      shared: { onPageHide: () => () => undefined, setInterval: () => 0, clearInterval: () => undefined },
    });
    shared(DIRECT);
    expect(worker.connections[0]!.sent.at(-1)).toMatchObject({ type: 'channel-open', muxUrl: MUX, path: PATH });
    expect(bridges).toEqual([MUX]);
  });
});
