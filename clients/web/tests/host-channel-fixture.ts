import type { Page, WebSocketRoute } from '@playwright/test';

import { HOST_CPU_TOPIC, HOST_HARDWARE_TOPIC } from '../src/host-channel-feed';
import type { HostCpuFrame } from '../src/host-cpu-feed';
import type { HostHardwareFrame } from '../src/host-hardware-feed';
import type { HostHealthSnapshot } from '../src/host-health';
import { isRecord, stringArray, tryParseJson } from '../src/json-value';
import { HOST_HEALTH_SNAPSHOT_TOPIC, REALTIME_PROTOCOL } from '../src/realtime-protocol';

type Frames = {
  [HOST_CPU_TOPIC]: HostCpuFrame;
  [HOST_HARDWARE_TOPIC]: HostHardwareFrame;
  [HOST_HEALTH_SNAPSHOT_TOPIC]: HostHealthSnapshot;
};

/** Serve sampler frames and optional checkout capabilities on the supplied socket pathname. */
export async function mockHostChannel(
  page: Page,
  socketPath: string,
  initial: Partial<Frames> = {},
  availableTopics: readonly string[] = [],
) {
  const samplerTopics = [HOST_CPU_TOPIC, HOST_HARDWARE_TOPIC, HOST_HEALTH_SNAPSHOT_TOPIC] as const;
  const topics = new Set([...samplerTopics, ...availableTopics]);
  const latest = new Map<string, { version: number; data: Frames[keyof Frames] }>();
  const subscriptions = new Map<WebSocketRoute, Set<string>>();
  let opened = 0;
  for (const topic of samplerTopics) {
    const data = initial[topic];
    if (data) latest.set(topic, { version: 1, data });
  }

  function sendLatest(socket: WebSocketRoute, topic: string) {
    const frame = latest.get(topic);
    if (frame) socket.send(JSON.stringify({ type: 'latest', topic, ...frame }));
  }

  await page.routeWebSocket(
    (url) => url.pathname === socketPath,
    (socket) => {
      opened++;
      const following = new Set<string>();
      subscriptions.set(socket, following);
      socket.onClose(() => {
        subscriptions.delete(socket);
      });
      socket.onMessage((message) => {
        const request = tryParseJson(message.toString());
        if (!isRecord(request)) return;
        if (request.type === 'hello') {
          socket.send(
            JSON.stringify({
              type: 'welcome',
              protocol: REALTIME_PROTOCOL,
              epoch: 'test-host',
              seq: 0,
              heartbeat_ms: 20_000,
              ...(availableTopics.length ? { available_topics: availableTopics } : {}),
            }),
          );
        }
        const requested = stringArray(request.topics);
        for (const topic of topics) {
          if (!requested.includes(topic)) continue;
          if (request.type === 'hello' || request.type === 'subscribe') {
            following.add(topic);
            sendLatest(socket, topic);
          } else if (request.type === 'unsubscribe') {
            following.delete(topic);
          }
        }
      });
    },
  );

  return {
    opened: () => opened,
    connections: () => subscriptions.size,
    followers(topic: string) {
      return [...subscriptions.values()].filter((following) => following.has(topic)).length;
    },
    publish<Topic extends keyof Frames>(topic: Topic, data: Frames[Topic]) {
      latest.set(topic, { version: (latest.get(topic)?.version ?? 0) + 1, data });
      for (const [socket, following] of subscriptions) {
        if (following.has(topic)) sendLatest(socket, topic);
      }
    },
  };
}
