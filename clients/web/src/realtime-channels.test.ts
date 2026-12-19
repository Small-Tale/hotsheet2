import { describe, expect, it, vi } from 'vitest';

import type { RealtimeSocket } from './realtime-channel';
import { createRealtimeChannels } from './realtime-channels';

const socket = (): RealtimeSocket => ({
  readyState: 0,
  onopen: null,
  onmessage: null,
  onclose: null,
  onerror: null,
  send: vi.fn(),
  close: vi.fn(),
});

describe('createRealtimeChannels (HS2-5K3XFW)', () => {
  it('shares one channel per server and channel name and opens it against that server', () => {
    const servers: string[] = [],
      opened: string[] = [],
      channels = createRealtimeChannels(
        (apiPath) => {
          servers.push(apiPath);
          return {
            realtimeWebSocketUrl: (name) => `ws://host${apiPath}/rt/${name}/ws`,
            realtimePoll: vi.fn(() => new Promise<never>(() => undefined)),
          };
        },
        {
          openSocket: (name) => {
            opened.push(name);
            return socket();
          },
        },
      );
    const a = channels.get('/p/a', 'host');
    expect(channels.get('/p/a', 'host')).toBe(a);
    expect(channels.get('/p/b', 'host')).not.toBe(a);
    expect(channels.get('/p/a', 'tickets')).not.toBe(a);
    expect(servers).toEqual(['/p/a', '/p/b', '/p/a']);
    // No subscriber, no connection.
    expect(opened).toEqual([]);
    const unsubscribe = a.subscribe('host_cpu', {});
    expect(opened).toEqual(['host']);
    unsubscribe();
    channels.closeAll();
    expect(channels.get('/p/a', 'host')).not.toBe(a);
  });

  it('retries and closes channels only for the reconnecting project route (HS2-WY8QZX)', () => {
    const report = vi.fn();
    const channels = createRealtimeChannels(
      (path) => ({
        realtimeWebSocketUrl: (name) => `ws://host${path}/rt/${name}/ws`,
        realtimePoll: vi.fn(),
      }),
      { openSocket: socket, reportProtocol: report },
    );
    const local = channels.get('/local', 'host');
    const remote = channels.get('/peer', 'host');
    const localRetry = vi.spyOn(local, 'retryIncompatible');
    const remoteRetry = vi.spyOn(remote, 'retryIncompatible');
    channels.retryIncompatible('/peer');
    expect(localRetry).not.toHaveBeenCalled();
    expect(remoteRetry).toHaveBeenCalledOnce();
    channels.close('/peer');
    expect(report.mock.calls).toEqual([['/peer', 'host', false]]);
    expect(channels.get('/local', 'host')).toBe(local);
    expect(channels.get('/peer', 'host')).not.toBe(remote);
  });
});

describe('channel lifecycle helpers (HS2-00JF6R)', () => {
  it('wakes only the named route, and passes each welcome build on', () => {
    // The welcome arms the channel's liveness timer.
    vi.stubGlobal('window', { setTimeout, clearTimeout });
    const builds: string[] = [];
    const sockets: RealtimeSocket[] = [];
    const channels = createRealtimeChannels(
      (path) => ({
        realtimeWebSocketUrl: (name) => `ws://host${path}/rt/${name}/ws`,
        realtimePoll: vi.fn(),
      }),
      {
        openSocket: () => {
          const opened = { ...socket(), readyState: 0 };
          sockets.push(opened);
          return opened;
        },
        onClientBuild: (build) => builds.push(build),
      },
    );
    const local = channels.get('/local', 'tickets');
    const remote = channels.get('/peer', 'tickets');
    const localWake = vi.spyOn(local, 'wake');
    const remoteWake = vi.spyOn(remote, 'wake');
    channels.wake('/peer');
    channels.wake('/unknown');
    expect(localWake).not.toHaveBeenCalled();
    expect(remoteWake).toHaveBeenCalledOnce();
    local.subscribe('store:*', {});
    const opened = sockets[0] as RealtimeSocket & { readyState: number };
    opened.readyState = 1;
    opened.onopen?.({} as Event);
    opened.onmessage?.({
      data: JSON.stringify({
        type: 'welcome',
        protocol: 1,
        epoch: 'C1',
        seq: 0,
        heartbeat_ms: 20_000,
        client_build: 'served-2',
      }),
    } as MessageEvent);
    expect(builds).toEqual(['served-2']);
    channels.closeAll();
    vi.unstubAllGlobals();
  });
});

describe('createRealtimeChannels sharing (HS2-BR87BQ)', () => {
  it('opens each channel socket by its direct URL and runs its long polls in the shared slots', async () => {
    vi.stubGlobal('window', globalThis);
    const urls: string[] = [];
    const granted: string[] = [];
    const realtimePoll = vi.fn((_name: string, query: URLSearchParams) => {
      granted.push(query.get('wait_ms') ?? '');
      return new Promise<never>(() => undefined);
    });
    const channels = createRealtimeChannels(
      (apiPath) => ({
        realtimeWebSocketUrl: (name) => `ws://host${apiPath}/rt/${name}/ws`,
        realtimePoll,
      }),
      {
        openSocketUrl: (url) => {
          urls.push(url);
          const opened = socket();
          // The socket never opens: two failed opens move the channel to its long poll.
          queueMicrotask(() => opened.onclose?.({} as CloseEvent));
          return opened;
        },
        pollSlots: {
          run: (_signal, poll) => poll({ contended: true }),
          onContention: () => () => undefined,
        },
      },
    );
    const channel = channels.get('/p/a', 'tickets');
    channel.subscribe('store:*', {});
    await vi.waitFor(
      () => {
        expect(realtimePoll).toHaveBeenCalled();
      },
      { timeout: 10_000 },
    );
    expect(urls).toEqual(['ws://host/p/a/rt/tickets/ws', 'ws://host/p/a/rt/tickets/ws']);
    // A contended slot caps the poll's wait to the one-second turn.
    expect(granted[0]).toBe('1000');
    channels.closeAll();
    vi.unstubAllGlobals();
  });
});
