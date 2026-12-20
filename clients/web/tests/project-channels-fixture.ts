import type { Page, Route, WebSocketRoute } from '@playwright/test';

import { isHostLatestKind } from '../src/host-channel-changes';
import { isRecord, stringArray, tryParseJson } from '../src/json-value';
import {
  HOST_MACHINE_PERMISSIONS_TOPIC,
  HOST_NOTIFICATIONS_TOPIC,
  HOST_PERMISSIONS_TOPIC,
  REALTIME_PROTOCOL,
} from '../src/realtime-protocol';

/**
 * HS2-AD0BXV: a mocked project's `tickets` and `host` real-time channels (docs/40), so a browser
 * spec delivers change events the way the server mirrors them (`realtime/mirror.rs`) instead of
 * through the legacy change stream that HS2-AD0BXV removes.
 *
 * - The tickets channel answers as the bridge-scoped connection of `checkout` (§40.15) and names the
 *   change-ring position it was served at (§40.19).
 * - The host channel advertises the permission and notification topics.
 * - Both serve the WebSocket and the genuine long poll (§40.5); a poll with nothing new waits for the
 *   next publish, never a fixed interval.
 *
 * `publish` takes a change event as the server records it, gives it the next change-ring cursor when
 * it names none, and routes it by kind: host must-deliver kinds and the ticket kinds as sequenced
 * events on `store:<store>`, permission and notification kinds on their own topics, and the host
 * latest-value kinds as latest values on `<kind>:<store>`. Terminal kinds belong to Terminal
 * control's channel, which this fixture does not serve.
 */

/** The change ring's server run the fixture's events name. */
export const FIXTURE_RING_EPOCH = 'fixture-ring';
const CHANNEL_EPOCH = 'fixture-channel';
const HOST_MUST = new Set(['turn_event', 'activity', 'announce']);
const PERMISSION_KINDS = new Set(['permission_asked', 'permission_resolved', 'permission_rules_changed']);
const NOTIFICATION_KINDS = new Set(['notification', 'notification_acknowledged']);
const HOST_AVAILABLE = [HOST_PERMISSIONS_TOPIC, HOST_MACHINE_PERMISSIONS_TOPIC, HOST_NOTIFICATIONS_TOPIC];
const POLL_WAIT_CAP_MS = 25_000;

type ChannelName = 'tickets' | 'host';

/** A change event as the server records it; `cursor` and `epoch` default to the fixture's ring. */
export interface FixtureChangeEvent {
  kind: string;
  store?: string;
  id?: string;
  slug?: string;
  cursor?: number;
  epoch?: string;
  [field: string]: unknown;
}

interface Sequenced {
  seq: number;
  topic: string;
  data: unknown;
}

interface Channel {
  name: ChannelName;
  seq: number;
  events: Sequenced[];
  latest: Map<string, { version: number; data: unknown }>;
  sockets: Map<WebSocketRoute, Set<string>>;
  waiters: Set<() => void>;
}

function covers(patterns: Iterable<string>, topic: string): boolean {
  for (const pattern of patterns)
    if (pattern === topic || (pattern.endsWith('*') && topic.startsWith(pattern.slice(0, -1)))) return true;
  return false;
}

export interface ProjectChannelsOptions {
  /** The browser-facing project id; its API path is `/__hotsheet/project-api/<project>`. */
  project?: string;
  /** The checkout the tickets channel is scoped to; defaults to the project id. */
  checkout?: string;
  /** While true, sockets are refused and polls answer 503, as when the server is unreachable. */
  down?: () => boolean;
  /**
   * The client build the web host serves, which its bridge adds to each channel socket's first
   * `welcome` (HS2-KPJWBK, HS2-00JF6R); undefined names none.
   */
  clientBuild?: () => string | undefined;
  /** The channels to serve; both by default. A spec that mocks the host channel itself names `tickets`. */
  channels?: readonly ChannelName[];
}

export async function mockProjectChannels(page: Page, options: ProjectChannelsOptions = {}) {
  const project = options.project ?? 'demo-checkout';
  const checkout = options.checkout ?? project;
  const apiPath = `/__hotsheet/project-api/${encodeURIComponent(project)}`;
  // Joined from segments, so the gate's exercise index does not read this fixture as a hook of every
  // bridge route that names a channel path (HS2-9A9G83).
  const channelPath = (name: ChannelName, transport: 'ws' | 'poll') => [apiPath, 'rt', name, transport].join('/');
  const channels: Record<ChannelName, Channel> = {
    tickets: { name: 'tickets', seq: 0, events: [], latest: new Map(), sockets: new Map(), waiters: new Set() },
    host: { name: 'host', seq: 0, events: [], latest: new Map(), sockets: new Map(), waiters: new Set() },
  };
  let ringCursor = 0;
  let welcomes = 0;
  let polls = 0;
  let opened = 0;

  const scope = (channel: Channel) =>
    channel.name === 'tickets'
      ? { checkout_scope: checkout, change_ring: { epoch: FIXTURE_RING_EPOCH, cursor: ringCursor } }
      : { available_topics: HOST_AVAILABLE };

  function wake(channel: Channel) {
    for (const waiter of [...channel.waiters]) waiter();
  }

  function sendLatest(socket: WebSocketRoute, channel: Channel, topics: Iterable<string>, seen: Map<string, number>) {
    for (const [topic, value] of channel.latest)
      if (covers(topics, topic) && seen.get(topic) !== value.version)
        socket.send(JSON.stringify({ type: 'latest', topic, ...value }));
  }

  function publishMust(channel: Channel, topic: string, data: unknown) {
    const event = { seq: ++channel.seq, topic, data };
    channel.events.push(event);
    for (const [socket, following] of channel.sockets)
      if (covers(following, topic)) socket.send(JSON.stringify({ type: 'event', ...event }));
    wake(channel);
  }

  function publishLatest(channel: Channel, topic: string, data: unknown) {
    const value = { version: (channel.latest.get(topic)?.version ?? 0) + 1, data };
    channel.latest.set(topic, value);
    for (const [socket, following] of channel.sockets)
      if (covers(following, topic)) socket.send(JSON.stringify({ type: 'latest', topic, ...value }));
    wake(channel);
  }

  async function serveSocket(channel: Channel, socket: WebSocketRoute) {
    if (options.down?.()) {
      await socket.close({ code: 1011, reason: 'Server unavailable' });
      return;
    }
    opened++;
    const following = new Set<string>();
    channel.sockets.set(socket, following);
    socket.onClose(() => {
      channel.sockets.delete(socket);
    });
    socket.onMessage((message) => {
      const request = tryParseJson(message.toString());
      if (!isRecord(request)) return;
      const topics = stringArray(request.topics);
      if (request.type === 'hello') {
        welcomes++;
        for (const topic of topics) following.add(topic);
        socket.send(
          JSON.stringify({
            type: 'welcome',
            protocol: REALTIME_PROTOCOL,
            epoch: CHANNEL_EPOCH,
            seq: channel.seq,
            heartbeat_ms: 20_000,
            ...scope(channel),
            ...(options.clientBuild?.() ? { client_build: options.clientBuild() } : {}),
          }),
        );
        const resume = isRecord(request.resume) ? request.resume : undefined;
        if (resume?.epoch === CHANNEL_EPOCH && typeof resume.after === 'number') {
          const after = resume.after;
          for (const event of channel.events)
            if (event.seq > after && covers(following, event.topic))
              socket.send(JSON.stringify({ type: 'event', ...event }));
        }
        const seen = new Map<string, number>();
        if (isRecord(request.seen))
          for (const [topic, version] of Object.entries(request.seen))
            if (typeof version === 'number') seen.set(topic, version);
        sendLatest(socket, channel, following, seen);
      } else if (request.type === 'subscribe') {
        for (const topic of topics) following.add(topic);
        sendLatest(socket, channel, topics, new Map());
      } else if (request.type === 'unsubscribe') {
        for (const topic of topics) following.delete(topic);
      }
    });
  }

  async function servePoll(channel: Channel, route: Route) {
    polls++;
    if (options.down?.()) {
      await route.fulfill({ status: 503, json: { error: 'Server unavailable' } }).catch(() => undefined);
      return;
    }
    const query = new URL(route.request().url()).searchParams;
    const topics = query.getAll('topic');
    const seen = new Map<string, number>();
    for (const entry of query.getAll('seen')) {
      const split = entry.indexOf(':');
      if (split > 0) seen.set(entry.slice(split + 1), Number(entry.slice(0, split)));
    }
    const epoch = query.get('epoch');
    const after = query.has('after') ? Number(query.get('after')) : undefined;
    const reply = () => {
      const reset = epoch !== null && epoch !== CHANNEL_EPOCH;
      const events =
        after === undefined || reset
          ? []
          : channel.events.filter((event) => event.seq > after && covers(topics, event.topic));
      const latest = [...channel.latest]
        .filter(([topic, value]) => covers(topics, topic) && seen.get(topic) !== value.version)
        .map(([topic, value]) => ({ topic, ...value }));
      return { protocol: REALTIME_PROTOCOL, epoch: CHANNEL_EPOCH, seq: channel.seq, reset, events, latest };
    };
    let answer = reply();
    if (after !== undefined && !answer.reset && !answer.events.length && !answer.latest.length) {
      const waitMs = Math.min(Number(query.get('wait_ms') ?? POLL_WAIT_CAP_MS) || 0, POLL_WAIT_CAP_MS);
      await new Promise<void>((resolve) => {
        const done = () => {
          clearTimeout(timer);
          channel.waiters.delete(done);
          resolve();
        };
        const timer = setTimeout(done, waitMs);
        channel.waiters.add(done);
      });
      answer = reply();
    }
    await route.fulfill({ json: { ...answer, ...scope(channel) } }).catch(() => undefined);
  }

  for (const channel of Object.values(channels)) {
    if (options.channels && !options.channels.includes(channel.name)) continue;
    await page.routeWebSocket(
      (url) => url.pathname === channelPath(channel.name, 'ws'),
      (socket) => serveSocket(channel, socket),
    );
    await page.route(
      (url) => url.pathname === channelPath(channel.name, 'poll'),
      (route) => servePoll(channel, route),
    );
  }

  return {
    apiPath,
    /** Deliver `event` as the server mirrors a recorded change; returns the event with its ring position. */
    publish(event: FixtureChangeEvent) {
      const cursor = event.cursor ?? ringCursor + 1;
      ringCursor = Math.max(ringCursor, cursor);
      const store = event.store ?? '';
      const recorded = { id: '', slug: '', ...event, store, cursor, epoch: event.epoch ?? FIXTURE_RING_EPOCH };
      const { kind } = recorded;
      if (kind.startsWith('terminal_') && !isHostLatestKind(kind))
        throw new Error(`${kind} belongs to Terminal control's terminal channel, which this fixture does not serve`);
      if (PERMISSION_KINDS.has(kind)) {
        const nudge = {
          kind,
          id: recorded.id,
          cursor,
          ...(typeof event.message === 'string' ? { message: event.message } : {}),
        };
        if (store === `checkout:${checkout}`) publishMust(channels.host, HOST_PERMISSIONS_TOPIC, nudge);
        publishMust(channels.host, HOST_MACHINE_PERMISSIONS_TOPIC, { ...nudge, store });
      } else if (NOTIFICATION_KINDS.has(kind)) {
        publishMust(channels.host, HOST_NOTIFICATIONS_TOPIC, { kind, id: recorded.id });
      } else if (HOST_MUST.has(kind)) {
        publishMust(channels.host, `store:${store}`, recorded);
      } else if (isHostLatestKind(kind)) {
        publishLatest(channels.host, `${kind}:${store}`, recorded);
      } else {
        publishMust(channels.tickets, `store:${store}`, recorded);
      }
      return recorded;
    },
    /** Channel `welcome`s sent, across both channels. */
    welcomes: () => welcomes,
    /** Channel sockets accepted, across both channels. */
    sockets: () => opened,
    /** Close every open socket of `name` (both channels when omitted), as a dropped connection does. */
    async closeSockets(name?: ChannelName) {
      const closing = (name ? [channels[name]] : Object.values(channels)).flatMap((channel) => [
        ...channel.sockets.keys(),
      ]);
      await Promise.all(closing.map((socket) => socket.close().catch(() => undefined)));
      return closing.length;
    },
    /** Channel long polls answered or held, across both channels. */
    polls: () => polls,
    /** Open channel sockets following `topic`. */
    followers(name: ChannelName, topic: string) {
      return [...channels[name].sockets.values()].filter((following) => covers(following, topic)).length;
    },
  };
}
