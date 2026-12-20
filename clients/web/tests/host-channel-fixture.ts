import type { Page, WebSocketRoute } from '@playwright/test';
import type WebSocket from 'ws';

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

/**
 * Serve sampler frames and optional checkout capabilities on the supplied socket pathname. With
 * `upstream` (opening the page socket's peer on a real server's host channel, such as
 * `openUpstreamSocket`), every other host topic is piped to that server, which sends the `welcome` and the mirrored host kinds such as `live_state`; only the
 * sampler topics stay synthetic (HS2-XJ0KD6).
 */
export async function mockHostChannel(
  page: Page,
  socketPath: string,
  initial: Partial<Frames> = {},
  availableTopics: readonly string[] = [],
  upstream?: (socket: WebSocketRoute) => WebSocket | undefined,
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
      const peer = upstream?.(socket);
      if (upstream && !peer) return;
      const pending: string[] = [];
      // Piped, the synthetic frames follow the server's `welcome`, as the server sends its own.
      let welcomed = !peer;
      peer?.on('open', () => {
        for (const message of pending.splice(0)) peer.send(message);
      });
      peer?.on('message', (data: Buffer, binary) => {
        if (binary) return;
        const text = data.toString('utf8');
        socket.send(text);
        const frame = tryParseJson(text);
        if (welcomed || !isRecord(frame) || frame.type !== 'welcome') return;
        welcomed = true;
        for (const topic of following) sendLatest(socket, topic);
      });
      socket.onMessage((message) => {
        const request = tryParseJson(message.toString());
        if (!isRecord(request)) return;
        if (peer) {
          // The server gets the request without the synthetic sampler topics.
          const kept = stringArray(request.topics).filter((topic) => !topics.has(topic));
          if (!('topics' in request) || request.type === 'hello' || kept.length) {
            const forwarded = JSON.stringify('topics' in request ? { ...request, topics: kept } : request);
            if (peer.readyState === peer.OPEN) peer.send(forwarded);
            else pending.push(forwarded);
          }
        } else if (request.type === 'hello') {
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
            if (welcomed) sendLatest(socket, topic);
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
