import type { Page, WebSocketRoute } from '@playwright/test';

import { HOST_HARDWARE_TOPIC } from '../src/host-channel-feed';
import type { HostHardwareFrame } from '../src/host-hardware-feed';
import { isRecord, stringArray, tryParseJson } from '../src/json-value';
import { REALTIME_PROTOCOL } from '../src/realtime-protocol';

/** The isolated test host keeps one current hardware reading and sends it whenever a client follows it. */
export async function mockHostHardwareChannel(page: Page, apiPath: string, initial: HostHardwareFrame) {
  let frame = initial;
  let version = 1;
  const followers = new Set<WebSocketRoute>();
  const sendLatest = (socket: WebSocketRoute) => {
    socket.send(JSON.stringify({ type: 'latest', topic: HOST_HARDWARE_TOPIC, version, data: frame }));
  };

  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/host/ws`,
    (socket) => {
      socket.onClose(() => {
        followers.delete(socket);
      });
      socket.onMessage((message) => {
        const request = tryParseJson(message.toString());
        if (!isRecord(request)) return;
        if (request.type === 'hello') {
          socket.send(
            JSON.stringify({
              type: 'welcome',
              protocol: REALTIME_PROTOCOL,
              epoch: 'test-hardware',
              seq: 0,
              heartbeat_ms: 20_000,
            }),
          );
        }
        if (!stringArray(request.topics).includes(HOST_HARDWARE_TOPIC)) return;
        if (request.type === 'hello' || request.type === 'subscribe') {
          followers.add(socket);
          sendLatest(socket);
        } else if (request.type === 'unsubscribe') {
          followers.delete(socket);
        }
      });
    },
  );

  return {
    followers: () => followers.size,
    publish(next: HostHardwareFrame) {
      frame = next;
      version++;
      for (const socket of followers) sendLatest(socket);
    },
  };
}
