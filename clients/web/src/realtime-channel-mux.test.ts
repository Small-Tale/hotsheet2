import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { RealtimeChannel, type RealtimeSocket } from './realtime-channel';
import {
  CHANNEL_MUX_PATH,
  channelCloseEvent,
  type ChannelMuxBridgeSocket,
  channelMuxRoute,
  ChannelSocketMultiplexer,
  createChannelSocketMultiplexers,
  isChannelMuxSocketPath,
  parseChannelMuxCommand,
  parseChannelMuxMessage,
} from './realtime-channel-mux';

/** A bridge socket the test drives. */
class FakeBridge implements ChannelMuxBridgeSocket {
  readyState = 0;
  readonly sent: Array<Record<string, unknown>> = [];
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
    this.sent.push(JSON.parse(data) as Record<string, unknown>);
  }
  close(): void {
    if (this.readyState === 3) return;
    this.closed = true;
    this.readyState = 3;
    this.emit('close', { code: 1000, reason: '' });
  }
  serverOpen(): void {
    this.readyState = 1;
    this.emit('open', {});
  }
  serverSend(message: unknown): void {
    this.emit('message', { data: typeof message === 'string' ? message : JSON.stringify(message) });
  }
  serverClose(): void {
    this.readyState = 3;
    this.emit('close', { code: 1006, reason: '' });
  }
}

/** A direct channel socket the test drives. */
class FakeDirect implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  readonly sent: string[] = [];
  closed = false;
  constructor(readonly url: string) {}
  send(data: string): void {
    if (this.readyState !== 1) throw new Error('sent on a socket that is not open');
    this.sent.push(data);
  }
  close(): void {
    this.closed = true;
    this.readyState = 3;
  }
  serverOpen(): void {
    this.readyState = 1;
    this.onopen?.(new Event('open'));
  }
  serverSend(data: unknown): void {
    this.onmessage?.(new MessageEvent('message', { data: JSON.stringify(data) }));
  }
  serverClose(): void {
    this.readyState = 3;
    this.onclose?.(channelCloseEvent(1006, ''));
  }
}

const MUX = 'ws://host.test/__hotsheet/channel-mux/ws';
const PATH = '/__hotsheet/project-api/p1/rt/tickets/ws?client=tab-1';
const DIRECT = `ws://host.test${PATH}`;

function harness(openTimeoutMs = 1_500) {
  const bridges: FakeBridge[] = [];
  const directs: FakeDirect[] = [];
  const mux = new ChannelSocketMultiplexer(
    MUX,
    (url) => {
      const bridge = new FakeBridge(url);
      bridges.push(bridge);
      return bridge;
    },
    (url) => {
      const direct = new FakeDirect(url);
      directs.push(direct);
      return direct;
    },
    openTimeoutMs,
  );
  return { mux, bridges, directs };
}

function track(socket: RealtimeSocket) {
  const events: string[] = [];
  socket.onopen = () => events.push('open');
  socket.onmessage = (event) => events.push(`message:${String(event.data)}`);
  socket.onclose = (event) => events.push(`close:${event.code}`);
  return events;
}

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe('channel mux frames (HS2-BR87BQ)', () => {
  it('accepts only versioned commands for channel socket paths', () => {
    expect(parseChannelMuxCommand({ version: 1, type: 'open', id: 1, path: PATH })).toEqual({
      version: 1,
      type: 'open',
      id: 1,
      path: PATH,
    });
    expect(
      parseChannelMuxCommand({
        version: 1,
        type: 'open',
        id: 2,
        path: '/__hotsheet/project-api/p1/terminal-control/c1/rt/terminal/ws',
      }),
    ).toMatchObject({ type: 'open' });
    expect(parseChannelMuxCommand({ version: 1, type: 'send', id: 1, data: '{}' })).toMatchObject({ type: 'send' });
    expect(parseChannelMuxCommand({ version: 1, type: 'close', id: 1 })).toMatchObject({ type: 'close' });
    for (const invalid of [
      null,
      [],
      { version: 2, type: 'open', id: 1, path: PATH },
      { version: 1, type: 'open', id: 0, path: PATH },
      { version: 1, type: 'open', id: 1.5, path: PATH },
      { version: 1, type: 'open', id: 1, path: '/__hotsheet/project-api/p1/ws/sync' },
      { version: 1, type: 'open', id: 1, path: '/__hotsheet/project-api/p1/terminals/t1/attach' },
      { version: 1, type: 'open', id: 1, path: 'http://elsewhere/__hotsheet/project-api/p1/rt/tickets/ws' },
      { version: 1, type: 'send', id: 1, data: 3 },
      { version: 1, type: 'subscribe', id: 1 },
    ])
      expect(parseChannelMuxCommand(invalid)).toBeUndefined();
  });

  it('reads bridge messages and keeps only an integer close code', () => {
    expect(parseChannelMuxMessage({ version: 1, type: 'opened', id: 3 })).toEqual({
      version: 1,
      type: 'opened',
      id: 3,
    });
    expect(parseChannelMuxMessage({ version: 1, type: 'message', id: 3, data: 'x' })).toMatchObject({ data: 'x' });
    expect(parseChannelMuxMessage({ version: 1, type: 'closed', id: 3, code: 4001, reason: 'ended' })).toEqual({
      version: 1,
      type: 'closed',
      id: 3,
      code: 4001,
      reason: 'ended',
    });
    expect(parseChannelMuxMessage({ version: 1, type: 'closed', id: 3, code: 'x' })).toEqual({
      version: 1,
      type: 'closed',
      id: 3,
    });
    expect(parseChannelMuxMessage({ version: 1, type: 'message', id: 3 })).toBeUndefined();
    expect(parseChannelMuxMessage({ version: 2, type: 'opened', id: 3 })).toBeUndefined();
  });

  it('routes only the page host’s own channel sockets through its mux', () => {
    expect(channelMuxRoute(DIRECT, 'http://host.test/app')).toEqual({ muxUrl: MUX, path: PATH });
    expect(channelMuxRoute(`wss://host.test${PATH}`, 'https://host.test/')).toEqual({
      muxUrl: `wss://host.test${CHANNEL_MUX_PATH}`,
      path: PATH,
    });
    expect(channelMuxRoute(`ws://other.test${PATH}`, 'http://host.test/')).toBeUndefined();
    expect(channelMuxRoute('ws://host.test/rt/tickets/ws', 'http://host.test/')).toBeUndefined();
    expect(channelMuxRoute('not a url', 'http://host.test/')).toBeUndefined();
    expect(isChannelMuxSocketPath(PATH)).toBe(true);
    expect(isChannelMuxSocketPath('//elsewhere/__hotsheet/project-api/p1/rt/tickets/ws')).toBe(false);
  });
});

describe('ChannelSocketMultiplexer (HS2-BR87BQ)', () => {
  it('carries several channel sockets on one bridge socket, each with its own frames', () => {
    const { mux, bridges } = harness();
    const tickets = mux.open(PATH, DIRECT);
    const host = mux.open(
      '/__hotsheet/project-api/p1/rt/host/ws',
      'ws://host.test/__hotsheet/project-api/p1/rt/host/ws',
    );
    const ticketEvents = track(tickets),
      hostEvents = track(host);
    expect(bridges).toHaveLength(1);
    expect(bridges[0]!.url).toBe(MUX);
    bridges[0]!.serverOpen();
    expect(bridges[0]!.sent).toEqual([
      { version: 1, type: 'open', id: 1, path: PATH },
      { version: 1, type: 'open', id: 2, path: '/__hotsheet/project-api/p1/rt/host/ws' },
    ]);
    bridges[0]!.serverSend({ version: 1, type: 'opened', id: 1 });
    bridges[0]!.serverSend({ version: 1, type: 'message', id: 1, data: '{"type":"welcome"}' });
    bridges[0]!.serverSend({ version: 1, type: 'opened', id: 2 });
    expect(ticketEvents).toEqual(['open', 'message:{"type":"welcome"}']);
    expect(hostEvents).toEqual(['open']);
    tickets.send('{"type":"hello"}');
    expect(bridges[0]!.sent.at(-1)).toEqual({ version: 1, type: 'send', id: 1, data: '{"type":"hello"}' });
    // A third socket opened while the bridge is open is announced at once.
    mux.open(PATH, DIRECT);
    expect(bridges[0]!.sent.at(-1)).toEqual({ version: 1, type: 'open', id: 3, path: PATH });
    expect(bridges).toHaveLength(1);
  });

  it('never sends for a socket that is not open, and closes the bridge with its last socket', () => {
    const { mux, bridges } = harness();
    const first = mux.open(PATH, DIRECT);
    const second = mux.open(PATH, DIRECT);
    first.send('early');
    bridges[0]!.serverOpen();
    expect(bridges[0]!.sent.filter((command) => command.type === 'send')).toEqual([]);
    bridges[0]!.serverSend({ version: 1, type: 'opened', id: 1 });
    first.close();
    expect(first.readyState).toBe(3);
    first.send('late');
    expect(bridges[0]!.sent.at(-1)).toEqual({ version: 1, type: 'close', id: 1 });
    expect(bridges[0]!.closed).toBe(false);
    second.close();
    expect(bridges[0]!.closed).toBe(true);
    expect(mux.connected).toBe(false);
    // The next socket opens a new bridge socket.
    mux.open(PATH, DIRECT);
    expect(bridges).toHaveLength(2);
  });

  it('ends a socket the bridge closes, passing its application close code', () => {
    const { mux, bridges } = harness();
    const socket = mux.open(PATH, DIRECT);
    const events = track(socket);
    bridges[0]!.serverOpen();
    bridges[0]!.serverSend({ version: 1, type: 'closed', id: 1, code: 4004, reason: 'gone' });
    expect(events).toEqual(['close:4004']);
    expect(mux.size).toBe(0);
    socket.close();
    expect(bridges[0]!.sent).toEqual([{ version: 1, type: 'open', id: 1, path: PATH }]);
  });

  it('ends every socket when a working bridge drops, then reconnects for the next socket', () => {
    const { mux, bridges, directs } = harness();
    const a = mux.open(PATH, DIRECT),
      b = mux.open(PATH, DIRECT);
    const aEvents = track(a),
      bEvents = track(b);
    bridges[0]!.serverOpen();
    bridges[0]!.serverSend({ version: 1, type: 'opened', id: 1 });
    bridges[0]!.serverClose();
    expect(aEvents).toEqual(['open', 'close:1006']);
    expect(bEvents).toEqual(['close:1006']);
    mux.open(PATH, DIRECT);
    expect(bridges).toHaveLength(2);
    // A bridge that carried the mux before is reconnected, never abandoned for direct sockets.
    bridges[1]!.serverClose();
    mux.open(PATH, DIRECT);
    expect(bridges).toHaveLength(3);
    expect(directs).toHaveLength(0);
  });

  it('falls back to direct sockets when the bridge never answers the upgrade', () => {
    const { mux, bridges, directs } = harness(1_500);
    const socket = mux.open(PATH, DIRECT);
    const events = track(socket);
    vi.advanceTimersByTime(1_500);
    expect(bridges[0]!.closed).toBe(true);
    expect(directs.map((direct) => direct.url)).toEqual([DIRECT]);
    directs[0]!.serverOpen();
    socket.send('{"type":"hello"}');
    expect(directs[0]!.sent).toEqual(['{"type":"hello"}']);
    directs[0]!.serverSend({ type: 'welcome' });
    expect(events).toEqual(['open', 'message:{"type":"welcome"}']);
    // Later sockets go straight to their own socket.
    const later = mux.open(PATH, DIRECT);
    expect(later).toBe(directs[1]);
    socket.close();
    expect(directs[0]!.closed).toBe(true);
  });

  it('falls back to direct sockets when the bridge refuses or breaks the contract before any answer', () => {
    const refused = harness();
    refused.mux.open(PATH, DIRECT);
    refused.bridges[0]!.serverClose();
    expect(refused.directs).toHaveLength(1);

    const broken = harness();
    broken.mux.open(PATH, DIRECT);
    broken.bridges[0]!.serverOpen();
    broken.bridges[0]!.serverSend('not json');
    expect(broken.bridges[0]!.closed).toBe(true);
    expect(broken.directs).toHaveLength(1);

    const directs: FakeDirect[] = [];
    const throwing = new ChannelSocketMultiplexer(
      MUX,
      () => {
        throw new Error('refused');
      },
      (url) => {
        const direct = new FakeDirect(url);
        directs.push(direct);
        return direct;
      },
    );
    throwing.open(PATH, DIRECT);
    expect(directs).toHaveLength(1);
    expect(throwing.open(PATH, DIRECT)).toBe(directs[1]);
  });

  it('ignores frames for unknown or closed sockets', () => {
    const { mux, bridges } = harness();
    const socket = mux.open(PATH, DIRECT);
    const events = track(socket);
    bridges[0]!.serverOpen();
    bridges[0]!.serverSend({ version: 1, type: 'message', id: 9, data: 'x' });
    bridges[0]!.serverSend({ version: 1, type: 'message', id: 1, data: 'before open' });
    expect(events).toEqual([]);
  });

  it('shares one multiplexer per mux URL', () => {
    const muxFor = createChannelSocketMultiplexers(
      (url) => new FakeBridge(url),
      (url) => new FakeDirect(url),
    );
    expect(muxFor(MUX)).toBe(muxFor(MUX));
    expect(muxFor(MUX)).not.toBe(muxFor('ws://other.test/__hotsheet/channel-mux/ws'));
  });

  it('runs a RealtimeChannel session and its reconnect over the mux', async () => {
    vi.useRealTimers();
    const { mux, bridges } = harness();
    const channel = new RealtimeChannel({
      channel: 'tickets',
      openSocket: () => mux.open(PATH, DIRECT),
      poll: () => Promise.reject(new Error('no poll')),
      delay: () => Promise.resolve(),
      setTimer: () => 0,
      clearTimer: () => undefined,
    });
    const events: number[] = [];
    channel.subscribe('store:*', { onEvent: (event) => events.push(event.seq) });
    bridges[0]!.serverOpen();
    bridges[0]!.serverSend({ version: 1, type: 'opened', id: 1 });
    const hello = JSON.parse(bridges[0]!.sent.at(-1)!.data as string) as { type: string; resume: unknown };
    expect(hello).toMatchObject({ type: 'hello', resume: null });
    const welcome = { type: 'welcome', protocol: 1, epoch: 'E1', seq: 4, heartbeat_ms: 20_000 };
    bridges[0]!.serverSend({ version: 1, type: 'message', id: 1, data: JSON.stringify(welcome) });
    bridges[0]!.serverSend({
      version: 1,
      type: 'message',
      id: 1,
      data: JSON.stringify({ type: 'event', seq: 5, topic: 'store:s', data: {} }),
    });
    expect(channel.status).toBe('open');
    expect(events).toEqual([5]);
    // The shared socket drops: the channel reconnects through a new one and resumes from its cursor.
    bridges[0]!.serverClose();
    await vi.waitFor(() => {
      expect(bridges).toHaveLength(2);
    });
    bridges[1]!.serverOpen();
    bridges[1]!.serverSend({ version: 1, type: 'opened', id: 2 });
    const resumed = JSON.parse(bridges[1]!.sent.at(-1)!.data as string) as { resume: unknown };
    expect(resumed.resume).toEqual({ epoch: 'E1', after: 5 });
    channel.close();
    expect(bridges[1]!.closed).toBe(true);
  });
});
