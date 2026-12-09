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
});
