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
