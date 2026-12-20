import { CHANGE_STREAM_HEARTBEAT_IDLE_MS, CHANGE_STREAM_HEARTBEAT_TYPE } from './change-stream-protocol';
import { createChannelSocketMultiplexers } from './realtime-channel-mux';
import { createChannelRelayPort } from './realtime-channel-relay';

type SharedPort = Pick<MessagePort, 'postMessage' | 'addEventListener' | 'start' | 'close'>;

/**
 * The change-stream SharedWorker's hub (HS2-NP7R42): each port relays its tab's real-time channel
 * sockets, which share one channel mux socket per web host across every port (HS2-BR87BQ, docs/40
 * §40.20). The legacy change-stream transport it once also hosted was removed with HS2-AD0BXV.
 */
export function createChangeStreamSharedHub(
  options: {
    openWebSocket?: (url: string) => WebSocket;
    now?: () => number;
    idleMs?: number;
  } = {},
) {
  const ports = new Map<SharedPort, { dispose(): void; lastSeen: number }>();
  const channelMuxFor = options.openWebSocket
    ? createChannelSocketMultiplexers(options.openWebSocket, options.openWebSocket)
    : createChannelSocketMultiplexers();
  const now = options.now ?? Date.now;
  const idleMs = options.idleMs ?? CHANGE_STREAM_HEARTBEAT_IDLE_MS;
  return {
    connect(port: SharedPort): void {
      const relay = createChannelRelayPort((event) => {
        port.postMessage(event);
      }, channelMuxFor);
      const owner = {
        dispose: () => {
          relay.dispose();
        },
        lastSeen: now(),
      };
      ports.set(port, owner);
      port.addEventListener('message', (event) => {
        owner.lastSeen = now();
        const data: unknown = event.data;
        const type = typeof data === 'object' && data !== null && 'type' in data ? data.type : undefined;
        if (type === 'dispose') {
          owner.dispose();
          port.close();
          ports.delete(port);
          return;
        }
        if (type === CHANGE_STREAM_HEARTBEAT_TYPE) {
          port.postMessage({ type: CHANGE_STREAM_HEARTBEAT_TYPE });
          return;
        }
        relay.handle(data);
      });
      port.start();
    },
    sweep(): void {
      for (const [port, owner] of ports) {
        if (now() - owner.lastSeen <= idleMs) continue;
        owner.dispose();
        port.close();
        ports.delete(port);
      }
    },
    portCount: () => ports.size,
  };
}
