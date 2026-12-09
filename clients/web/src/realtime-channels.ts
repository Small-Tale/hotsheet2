import type { Api } from './api';
import { RealtimeChannel, type RealtimeChannelOptions } from './realtime-channel';
import type { RealtimeChannelName } from './realtime-protocol';

/**
 * One {@link RealtimeChannel} per server and channel (HS2-5K3XFW, docs/40). Every surface that follows a
 * server's channel shares its one socket or long poll; a channel with no subscribers holds no connection.
 */
export function createRealtimeChannels(
  api: (apiPath: string) => Pick<Api, 'realtimeWebSocketUrl' | 'realtimePoll'>,
  options: Partial<Pick<RealtimeChannelOptions, 'openSocket'>> = {},
) {
  const channels = new Map<string, RealtimeChannel>();
  return {
    get(apiPath: string, channel: RealtimeChannelName): RealtimeChannel {
      const key = `${channel}\0${apiPath}`;
      let found = channels.get(key);
      if (!found) {
        const server = api(apiPath);
        found = new RealtimeChannel({
          channel,
          openSocket: options.openSocket ?? ((name) => new WebSocket(server.realtimeWebSocketUrl(name))),
          poll: (name, query, signal) => server.realtimePoll(name, query, signal),
        });
        channels.set(key, found);
      }
      return found;
    },
    /** Close every channel (the app is being torn down). */
    closeAll(): void {
      for (const channel of channels.values()) channel.close();
      channels.clear();
    },
  };
}

export type RealtimeChannels = ReturnType<typeof createRealtimeChannels>;
