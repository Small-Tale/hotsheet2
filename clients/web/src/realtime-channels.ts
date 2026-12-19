import type { Api } from './api';
import { RealtimeChannel, type RealtimeChannelOptions } from './realtime-channel';
import type { RealtimeChannelName } from './realtime-protocol';

/**
 * One {@link RealtimeChannel} per server and channel (HS2-5K3XFW, docs/40). Every surface that follows a
 * server's channel shares its one socket or long poll; a channel with no subscribers holds no connection.
 */
export function createRealtimeChannels(
  api: (apiPath: string) => Pick<Api, 'realtimeWebSocketUrl' | 'realtimePoll'>,
  options: Partial<Pick<RealtimeChannelOptions, 'openSocket' | 'onClientBuild'>> & {
    reportProtocol?: (apiPath: string, channel: RealtimeChannelName, incompatible: boolean) => void;
  } = {},
) {
  const servers = new Map<string, Map<RealtimeChannelName, RealtimeChannel>>();
  function close(apiPath: string): void {
    const channels = servers.get(apiPath);
    if (!channels) return;
    servers.delete(apiPath);
    for (const [name, channel] of channels) {
      channel.close();
      options.reportProtocol?.(apiPath, name, false);
    }
  }
  return {
    get(apiPath: string, channel: RealtimeChannelName): RealtimeChannel {
      let channels = servers.get(apiPath);
      if (!channels) {
        channels = new Map<RealtimeChannelName, RealtimeChannel>();
        servers.set(apiPath, channels);
      }
      let found = channels.get(channel);
      if (!found) {
        const server = api(apiPath);
        found = new RealtimeChannel({
          channel,
          openSocket: options.openSocket ?? ((name) => new WebSocket(server.realtimeWebSocketUrl(name))),
          poll: (name, query, signal) => server.realtimePoll(name, query, signal),
          ...(options.onClientBuild ? { onClientBuild: options.onClientBuild } : {}),
        });
        found.onStatus((status) => {
          if (status === 'incompatible') options.reportProtocol?.(apiPath, channel, true);
          else if (status === 'open' || status === 'polling') options.reportProtocol?.(apiPath, channel, false);
        });
        channels.set(channel, found);
      }
      return found;
    },
    retryIncompatible(apiPath: string): void {
      for (const channel of servers.get(apiPath)?.values() ?? []) channel.retryIncompatible();
    },
    /** Retry every channel of this server now if it is backing off (HS2-ZTAJ1R, HS2-00JF6R). */
    wake(apiPath: string): void {
      for (const channel of servers.get(apiPath)?.values() ?? []) channel.wake();
    },
    close,
    /** Close every channel (the app is being torn down). */
    closeAll(): void {
      for (const apiPath of servers.keys()) close(apiPath);
    },
  };
}

export type RealtimeChannels = ReturnType<typeof createRealtimeChannels>;
