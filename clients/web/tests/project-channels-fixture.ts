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
 * control's `terminal` channel, on `store:` (§40.17); a spec opts into serving it (HS2-KDMHCQ), and
 * its project names a `terminalControlServerId` so the page follows it.
 */

/** The change ring's server run the fixture's events name. */
export const FIXTURE_RING_EPOCH = 'fixture-ring';
const CHANNEL_EPOCH = 'fixture-channel';
const HOST_MUST = new Set(['turn_event', 'activity', 'announce']);
const PERMISSION_KINDS = new Set(['permission_asked', 'permission_resolved', 'permission_rules_changed']);
const NOTIFICATION_KINDS = new Set(['notification', 'notification_acknowledged']);
const HOST_AVAILABLE = [HOST_PERMISSIONS_TOPIC, HOST_MACHINE_PERMISSIONS_TOPIC, HOST_NOTIFICATIONS_TOPIC];
const POLL_WAIT_CAP_MS = 25_000;

type ChannelName = 'tickets' | 'host' | 'terminal';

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
  /** Topics a long poll has resumed (named an `after` position) on; that page follows them by poll. */
  polled: Set<string>;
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
  /**
   * The channels to serve; `tickets` and `host` by default. A spec that mocks the host channel itself
   * names `tickets`; one whose terminal kinds reach Terminal control adds `terminal` (HS2-KDMHCQ).
   */
  channels?: readonly ChannelName[];
  /**
   * Also serve every other mocked project's channels at its own API path, its tickets channel scoped
   * to that project's own checkout. Every project's sockets and polls get the published events, as a
   * spec's one mocked server's would (HS2-KDMHCQ). The legacy poll and socket answers cover every
   * project too (HS2-9BP195).
   */
  anyProject?: boolean;
  /**
   * The heartbeat interval each `welcome` names; 20 s by default. The fixture sends no heartbeat
   * frames, so a page counts a socket quiet for two intervals as dead and reconnects. A spec whose
   * cases jump a fake clock or outlast that names `0`, which turns the page's watchdog off
   * (HS2-KDMHCQ).
   */
  heartbeatMs?: number;
  /**
   * Whether to serve the channel sockets; true by default. A page whose init script replaces
   * `WebSocket` with its own fake names `false`: Playwright's socket routing wraps the page's
   * `WebSocket` and would carry that fake's frames, so the page's channels run on the long poll
   * alone (HS2-KDMHCQ).
   */
  sockets?: boolean;
  /**
   * Answer the client's legacy change long poll empty (503 while `down`), as mocked specs did before
   * their events moved to the channels (HS2-SEZK6F). On by default; a spec that mocks the legacy
   * stream itself passes `false`. HS2-S17XGB removes this with the client's legacy stream.
   */
  legacyPoll?: boolean;
  /**
   * Also hold the client's legacy change socket open and quiet, refused while `down`; off by default,
   * when it reaches the dev bridge, which refuses a mocked project. A spec whose legacy-stream health
   * shows on screen (standby's freshness) turns it on (HS2-SEZK6F).
   */
  legacySocket?: boolean;
}

/**
 * Answer the client's legacy change stream with no change while the client still runs it
 * (HS2-SEZK6F): its long poll (`<apiPath>/ws/poll`) answers the handshake and zero-wait catch-ups
 * at once and a long poll when its timeout runs out, as the server does while nothing changes, and
 * with `socket: true` its socket (`<apiPath>/ws/sync`) opens and stays quiet. While `down`, the
 * socket is refused and the poll answers 503. Specs take their events from the project's channels;
 * HS2-S17XGB removes this with the client's legacy stream.
 */
export async function answerLegacyChangePoll(
  page: Page,
  apiPath: string,
  down?: () => boolean,
  { socket = false, anyProject = false }: { socket?: boolean; anyProject?: boolean } = {},
) {
  // With `anyProject`, every mocked project's legacy stream, as the channels serve every project's;
  // otherwise another project's stream reaches the dev bridge, whose "session is not open" answer
  // starts host-restart recovery and its toast (HS2-9BP195). Joined from segments (HS2-9A9G83).
  const projectPrefix = ['', '__hotsheet', 'project-api', ''].join('/');
  const legacyPath = (url: URL, leaf: 'sync' | 'poll') => {
    if (url.pathname === `${apiPath}/ws/${leaf}`) return true;
    if (!anyProject || !url.pathname.startsWith(projectPrefix)) return false;
    const [id, ...rest] = url.pathname.slice(projectPrefix.length).split('/');
    return Boolean(id) && rest.join('/') === ['ws', leaf].join('/');
  };
  const open = new Set<WebSocketRoute>();
  if (socket)
    await page.routeWebSocket(
      (url) => legacyPath(url, 'sync'),
      async (route) => {
        if (down?.()) {
          await route.close({ code: 1011, reason: 'Server unavailable' });
          return;
        }
        open.add(route);
        route.onClose(() => open.delete(route));
      },
    );
  await page.route(
    (url) => legacyPath(url, 'poll'),
    async (route) => {
      if (down?.()) {
        await route.fulfill({ status: 503, json: { error: 'Server unavailable' } }).catch(() => undefined);
        return;
      }
      const query = new URL(route.request().url()).searchParams;
      const since = query.get('since');
      const waitMs = Math.min(Number(query.get('timeout_ms') ?? POLL_WAIT_CAP_MS) || 0, POLL_WAIT_CAP_MS);
      if (since !== null && waitMs > 0) await new Promise((resolve) => setTimeout(resolve, waitMs));
      await route.fulfill({ json: { cursor: Number(since ?? 0), events: [], overflow: false } }).catch(() => undefined);
    },
  );
  return {
    /** Close the open legacy sockets, as a dropped connection does. */
    async closeSockets() {
      const closing = [...open];
      await Promise.all(closing.map((route) => route.close().catch(() => undefined)));
      return closing.length;
    },
  };
}

export async function mockProjectChannels(page: Page, options: ProjectChannelsOptions = {}) {
  const project = options.project ?? 'demo-checkout';
  const checkout = options.checkout ?? project;
  const apiPath = `/__hotsheet/project-api/${encodeURIComponent(project)}`;
  // Joined from segments, so the gate's exercise index does not read this fixture as a hook of every
  // bridge route that names a channel path (HS2-9A9G83).
  const channelPath = (name: ChannelName, transport: 'ws' | 'poll') => [apiPath, 'rt', name, transport].join('/');
  const projectPrefix = ['', '__hotsheet', 'project-api', ''].join('/');
  /** The checkout a channel URL is scoped to, or undefined when this fixture does not serve it. */
  const servedCheckout = (url: URL, name: ChannelName, transport: 'ws' | 'poll'): string | undefined => {
    if (url.pathname === channelPath(name, transport)) return checkout;
    if (!options.anyProject || !url.pathname.startsWith(projectPrefix)) return undefined;
    const [id, ...rest] = url.pathname.slice(projectPrefix.length).split('/');
    return id && rest.join('/') === ['rt', name, transport].join('/') ? decodeURIComponent(id) : undefined;
  };
  const channels: Record<ChannelName, Channel> = {
    tickets: {
      name: 'tickets',
      seq: 0,
      events: [],
      latest: new Map(),
      sockets: new Map(),
      waiters: new Set(),
      polled: new Set(),
    },
    host: {
      name: 'host',
      seq: 0,
      events: [],
      latest: new Map(),
      sockets: new Map(),
      waiters: new Set(),
      polled: new Set(),
    },
    terminal: {
      name: 'terminal',
      seq: 0,
      events: [],
      latest: new Map(),
      sockets: new Map(),
      waiters: new Set(),
      polled: new Set(),
    },
  };
  const served = new Set<ChannelName>(options.channels ?? ['tickets', 'host']);
  let ringCursor = 0;
  /** The channels' server run; `restart` starts another, as a restarted host does (HS2-SEZK6F). */
  let channelEpoch = CHANNEL_EPOCH;
  let runs = 0;
  let welcomes = 0;
  let polls = 0;
  let opened = 0;
  let attempts = 0;

  const scope = (channel: Channel, scoped = checkout) => {
    if (channel.name === 'tickets')
      return { checkout_scope: scoped, change_ring: { epoch: FIXTURE_RING_EPOCH, cursor: ringCursor } };
    return channel.name === 'host' ? { available_topics: HOST_AVAILABLE } : {};
  };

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

  async function serveSocket(channel: Channel, socket: WebSocketRoute, scoped: string) {
    attempts++;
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
            epoch: channelEpoch,
            seq: channel.seq,
            heartbeat_ms: options.heartbeatMs ?? 20_000,
            ...scope(channel, scoped),
            ...(options.clientBuild?.() ? { client_build: options.clientBuild() } : {}),
          }),
        );
        const resume = isRecord(request.resume) ? request.resume : undefined;
        if (resume?.epoch === channelEpoch && typeof resume.after === 'number') {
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

  async function servePoll(channel: Channel, route: Route, scoped: string) {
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
    if (after !== undefined) for (const topic of topics) channel.polled.add(topic);
    const reply = () => {
      const reset = epoch !== null && epoch !== channelEpoch;
      const events =
        after === undefined || reset
          ? []
          : channel.events.filter((event) => event.seq > after && covers(topics, event.topic));
      const latest = [...channel.latest]
        .filter(([topic, value]) => covers(topics, topic) && seen.get(topic) !== value.version)
        .map(([topic, value]) => ({ topic, ...value }));
      return { protocol: REALTIME_PROTOCOL, epoch: channelEpoch, seq: channel.seq, reset, events, latest };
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
    await route.fulfill({ json: { ...answer, ...scope(channel, scoped) } }).catch(() => undefined);
  }

  /** Open channel sockets following `topic`. */
  const followers = (name: ChannelName, topic: string) =>
    [...channels[name].sockets.values()].filter((following) => covers(following, topic)).length;

  for (const channel of Object.values(channels)) {
    if (!served.has(channel.name)) continue;
    if (options.sockets !== false)
      await page.routeWebSocket(
        (url) => servedCheckout(url, channel.name, 'ws') !== undefined,
        (socket) => serveSocket(channel, socket, servedCheckout(new URL(socket.url()), channel.name, 'ws') ?? checkout),
      );
    await page.route(
      (url) => servedCheckout(url, channel.name, 'poll') !== undefined,
      (route) =>
        servePoll(channel, route, servedCheckout(new URL(route.request().url()), channel.name, 'poll') ?? checkout),
    );
  }

  const legacy =
    options.legacyPoll === false
      ? undefined
      : await answerLegacyChangePoll(page, apiPath, options.down, {
          socket: options.legacySocket === true && options.sockets !== false,
          anyProject: options.anyProject === true,
        });

  return {
    apiPath,
    /** Deliver `event` as the server mirrors a recorded change; returns the event with its ring position. */
    publish(event: FixtureChangeEvent) {
      const cursor = event.cursor ?? ringCursor + 1;
      ringCursor = Math.max(ringCursor, cursor);
      const store = event.store ?? '';
      const recorded = { id: '', slug: '', ...event, store, cursor, epoch: event.epoch ?? FIXTURE_RING_EPOCH };
      const { kind } = recorded;
      if (kind.startsWith('terminal_') && !isHostLatestKind(kind)) {
        if (!served.has('terminal'))
          throw new Error(`${kind} belongs to Terminal control's terminal channel, which this spec does not serve`);
        publishMust(channels.terminal, `store:${store}`, recorded);
      } else if (PERMISSION_KINDS.has(kind)) {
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
    /**
     * Set `topic`'s latest value on channel `name` as the server publishes a sampler or snapshot topic,
     * such as the host channel's CPU frames (HS2-KDMHCQ).
     */
    latest(name: ChannelName, topic: string, data: unknown) {
      publishLatest(channels[name], topic, data);
    },
    /**
     * Start another server run, as a restarted host does: the channels name a new epoch and forget
     * their events and latest values, so a page that resumes or polls with the old epoch is reset
     * (docs/40 §40.5, HS2-SEZK6F). Open sockets stay open; close them with `closeSockets`.
     */
    restart() {
      channelEpoch = `${CHANNEL_EPOCH}-${++runs}`;
      for (const channel of Object.values(channels)) {
        channel.seq = 0;
        channel.events = [];
        channel.latest.clear();
        channel.polled.clear();
      }
    },
    /** Channel `welcome`s sent, across the served channels. */
    welcomes: () => welcomes,
    /** Channel sockets accepted, across the served channels. */
    sockets: () => opened,
    /** Channel socket opens tried, accepted or refused while `down`, across the served channels (HS2-KDMHCQ). */
    attempts: () => attempts,
    /** Close every open socket of `name` (every channel when omitted), as a dropped connection does. */
    async closeSockets(name?: ChannelName) {
      const closing = (name ? [channels[name]] : Object.values(channels)).flatMap((channel) => [
        ...channel.sockets.keys(),
      ]);
      await Promise.all(closing.map((socket) => socket.close().catch(() => undefined)));
      // Every socket includes the legacy stream's while the client still runs it (HS2-SEZK6F).
      return closing.length + (name ? 0 : ((await legacy?.closeSockets()) ?? 0));
    },
    /** Channel long polls answered or held, across the served channels. */
    polls: () => polls,
    /** Open channel sockets following `topic`. */
    followers,
    /**
     * Whether a page follows `topic` on channel `name`: an open socket subscribes to it, or a long
     * poll has resumed on it, so an event published now reaches that page (HS2-KDMHCQ).
     */
    following(name: ChannelName, topic: string) {
      return followers(name, topic) > 0 || covers(channels[name].polled, topic);
    },
  };
}
