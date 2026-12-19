/**
 * Which browser socket a real-time channel uses (HS2-BR87BQ, docs/40 §40.20).
 *
 * - `shared`: the change-stream SharedWorker carries every tab's channel sockets on one channel mux
 *   socket per web host (`realtime-channel-relay.ts`).
 * - `page`: this tab carries its own channel sockets on one channel mux socket per web host
 *   (`realtime-channel-mux.ts`), the fallback where SharedWorker is unavailable or refused.
 * - `off`: each channel opens its own socket.
 *
 * The mode follows the legacy stream's cross-tab adoption gate: `hotsheet.change-stream-worker=true`
 * shares, and `hotsheet.change-stream-shared-worker=false` keeps the sharing to the tab. A channel of a
 * server reached without the web host's bridge always uses its own socket.
 */
import type { RealtimeSocket } from './realtime-channel';
import { type ChannelMuxBridgeSocket, channelMuxRoute, createChannelSocketMultiplexers } from './realtime-channel-mux';
import { type ChannelRelayPort, createSharedChannelSockets } from './realtime-channel-relay';

export type ChannelSocketSharingMode = 'off' | 'page' | 'shared';

/** The mode for the legacy worker settings and whether this context has SharedWorker. */
export function channelSocketSharingMode(
  workerEnabled: boolean,
  sharedWorkerEnabled: boolean,
  sharedWorkerAvailable = typeof SharedWorker !== 'undefined',
): ChannelSocketSharingMode {
  if (!workerEnabled) return 'off';
  return sharedWorkerEnabled && sharedWorkerAvailable ? 'shared' : 'page';
}

/** A connection to the change-stream SharedWorker for relayed channel sockets, or undefined. */
export function connectChannelSharedWorker(): ChannelRelayPort | undefined {
  if (typeof SharedWorker === 'undefined') return undefined;
  let worker: SharedWorker;
  try {
    // The same script and name as the legacy stream's worker, so both reach one instance (HS2-NP7R42).
    worker = new SharedWorker(new URL('./change-stream.shared-worker.ts', import.meta.url), {
      type: 'module',
      name: 'hotsheet-change-stream',
    });
  } catch {
    // Older WebKit/Tauri contexts may expose SharedWorker but refuse a module worker.
    return undefined;
  }
  return {
    postMessage: (message) => {
      worker.port.postMessage(message);
    },
    onMessage: (listener) => {
      worker.port.addEventListener('message', (event) => {
        listener(event.data);
      });
      worker.port.start();
    },
    onError: (listener) => {
      worker.addEventListener('error', () => {
        listener();
      });
    },
    close: () => {
      worker.port.close();
    },
  };
}

export interface ChannelSocketSharingOptions {
  mode: ChannelSocketSharingMode;
  /** The page's own address; the mux is the web host's. */
  pageHref?: () => string;
  connectSharedWorker?: () => ChannelRelayPort | undefined;
  openBridge?: (url: string) => ChannelMuxBridgeSocket;
  openDirect?: (url: string) => RealtimeSocket;
  /** Passed to the shared sockets (tests). */
  shared?: Omit<Parameters<typeof createSharedChannelSockets>[0], 'connect' | 'fallback'>;
}

/** Open a channel socket for its direct URL, sharing it as the mode says. One per page. */
export function createChannelSocketSharing(
  options: ChannelSocketSharingOptions,
): (directUrl: string) => RealtimeSocket {
  const openDirect = options.openDirect ?? ((url: string) => new WebSocket(url));
  const pageHref = options.pageHref ?? (() => location.href);
  const pageMuxFor = createChannelSocketMultiplexers(options.openBridge, openDirect);
  const shared =
    options.mode === 'shared'
      ? createSharedChannelSockets({
          ...options.shared,
          connect: options.connectSharedWorker ?? connectChannelSharedWorker,
          fallback: (route, directUrl) => pageMuxFor(route.muxUrl).open(route.path, directUrl),
        })
      : undefined;
  return (directUrl) => {
    const route = options.mode === 'off' ? undefined : channelMuxRoute(directUrl, pageHref());
    if (!route) return openDirect(directUrl);
    return shared ? shared.open(route, directUrl) : pageMuxFor(route.muxUrl).open(route.path, directUrl);
  };
}
