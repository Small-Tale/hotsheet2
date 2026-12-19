import type { IncomingMessage } from 'node:http';
import type { Duplex } from 'node:stream';

import WebSocket, { WebSocketServer } from 'ws';

import { CHANGE_WS_MUX_PATH, type ChangeWsCommand, type ChangeWsMessage, parseChangeWsCommand } from './change-ws-mux';
import {
  browserAuthRequest,
  isTicketsScopeClient,
  onRemoteProjectSessionClosed,
  projectChangeStoreIds,
  projectChangeWebSocketUrl,
  projectRemoteWebSocketOptions,
  projectTerminalWebSocketUrl,
  remoteBrowserAuthRequired,
} from './project-bridge';
import {
  CHANNEL_MUX_MAX_SOCKETS,
  CHANNEL_MUX_PATH,
  CHANNEL_MUX_SOCKET_PATH,
  type ChannelMuxCommand,
  type ChannelMuxMessage,
  parseChannelMuxCommand,
} from './realtime-channel-mux';
import { isRemoteProjectId } from './remote-projects/identity';
import { closeLikeUpstream, relayableCloseCode } from './ws-close-relay';

const browserAttach = /^\/__hotsheet\/project-api\/([^/]+)\/terminals\/([^/]+)\/attach$/;
const browserSync = /^\/__hotsheet\/project-api\/([^/]+)\/ws\/sync$/;
/** A real-time channel socket (HS2-78H260, docs/40); it reaches the project's server like `/ws/sync`. */
const browserRealtime = CHANNEL_MUX_SOCKET_PATH;
type TargetResolver = (projectId: string, terminalId: string) => string | undefined | Promise<string | undefined>;
type SyncTargetResolver = (projectId: string, client?: string) => string | undefined | Promise<string | undefined>;

/** A resolver that never yields a cross-server tab, for a session without the local grant (HS2-F04J42). */
export function hideRemoteProjects<Rest extends unknown[]>(
  resolve: (projectId: string, ...rest: Rest) => string | undefined | Promise<string | undefined>,
): (projectId: string, ...rest: Rest) => string | undefined | Promise<string | undefined> {
  return (projectId, ...rest) => (isRemoteProjectId(projectId) ? undefined : resolve(projectId, ...rest));
}
type StoreResolver = (projectId: string) => string[] | undefined;
/** The web client build this host serves (HS2-KPJWBK); undefined when it is unknown. */
type ClientBuildResolver = () => string | undefined;
type RemoteUpstreamOptions = NonNullable<Awaited<ReturnType<typeof projectRemoteWebSocketOptions>>>;

export function webSocketRawText(data: WebSocket.RawData): string {
  if (Array.isArray(data)) return Buffer.concat(data).toString('utf8');
  if (Buffer.isBuffer(data)) return data.toString('utf8');
  return Buffer.from(data).toString('utf8');
}

/**
 * A real-time channel's `welcome` frame with the served client build added (HS2-KPJWBK, HS2-00JF6R),
 * or undefined for any other frame or an unknown build, which then passes unchanged. Every channel
 * (re)connection starts with one, so a page that outlived a host restart learns of a newer bundle
 * without polling, as the change mux's subscription answers tell it today.
 */
export function withRealtimeClientBuild(frame: string, build: string | undefined): string | undefined {
  if (!build) return undefined;
  let message: unknown;
  try {
    message = JSON.parse(frame);
  } catch {
    return undefined;
  }
  if (typeof message !== 'object' || message === null || Array.isArray(message)) return undefined;
  if ((message as { type?: unknown }).type !== 'welcome') return undefined;
  return JSON.stringify({ ...message, client_build: build });
}

export async function browserTerminalAttachTarget(
  requestUrl: string | undefined,
  resolveTarget: TargetResolver = projectTerminalWebSocketUrl,
): Promise<string | undefined> {
  if (!requestUrl) return undefined;
  const request = new URL(requestUrl, 'http://localhost'),
    match = request.pathname.match(browserAttach);
  const [, project, terminal] = match ?? [];
  if (project === undefined || terminal === undefined) return undefined;
  try {
    const target = await resolveTarget(decodeURIComponent(project), decodeURIComponent(terminal));
    return target === undefined ? undefined : withTerminalReplayParams(target, request.searchParams);
  } catch {
    return undefined;
  }
}

/** The attach parameters a viewer negotiates its replay with (HS2-K93QHA). Only these pass from
 * the credential-free browser path to the authenticated upstream, which ignores any it predates. */
export const TERMINAL_REPLAY_PARAMS = [
  'replay_protocol',
  'replay_max_bytes',
  'replay_encoding',
  'resume_from',
  'replay_tail_bytes',
] as const;

export function withTerminalReplayParams(target: string, browser: URLSearchParams): string {
  const present = TERMINAL_REPLAY_PARAMS.filter((name) => browser.has(name));
  if (present.length === 0) return target;
  const url = new URL(target);
  for (const name of present) url.searchParams.set(name, browser.get(name) ?? '');
  return url.toString();
}

export async function browserProjectWebSocketTarget(
  requestUrl: string | undefined,
  resolveTerminal: TargetResolver = projectTerminalWebSocketUrl,
  resolveSync: SyncTargetResolver = projectChangeWebSocketUrl,
): Promise<string | undefined> {
  if (!requestUrl) return undefined;
  const url = new URL(requestUrl, 'http://localhost'),
    sync = url.pathname.match(browserSync),
    realtime = url.pathname.match(browserRealtime);
  if (realtime) {
    // The project's authenticated server address, with the channel's path in place of the change
    // stream's. The host channel (Systems capacity) and the tickets channel (orchestration target
    // lines, HS2-PYP3P1, timeline, HS2-MA5VQA, run events, HS2-MV2YGD, and worker views, HS2-RK9DY5)
    // use the server-side session's checkout; the terminal channel has none. A terminal-control
    // scope (HS2-3Z0TNH) only ever names the terminal channel.
    const [, project, terminalControl, channel] = realtime;
    if (project === undefined || (terminalControl && channel !== 'terminal')) return undefined;
    try {
      const resolved = await resolveSync(decodeURIComponent(project));
      if (resolved === undefined) return undefined;
      const target = new URL(resolved);
      target.pathname = `/rt/${channel}/ws`;
      target.searchParams.delete('client');
      if (channel === 'terminal') target.searchParams.delete('checkout');
      // HS2-44YMZ1: a tab that names itself binds its tickets channel to this project's checkout
      // scope (docs/40 §40.15), so the server delivers only the checkout's own and linked stores'
      // change events and holds the tab's presence lease. The checkout is always the bridge's own.
      const client = url.searchParams.get('client');
      if (
        channel === 'tickets' &&
        target.searchParams.has('checkout') &&
        url.searchParams.getAll('client').length === 1 &&
        isTicketsScopeClient(client)
      ) {
        target.searchParams.set('scope', 'checkout');
        target.searchParams.set('client', client);
      }
      return target.toString();
    } catch {
      return undefined;
    }
  }
  const syncProject = sync?.[1];
  if (syncProject !== undefined) {
    try {
      return await resolveSync(decodeURIComponent(syncProject), url.searchParams.get('client') ?? undefined);
    } catch {
      return undefined;
    }
  }
  return browserTerminalAttachTarget(requestUrl, resolveTerminal);
}

/** Whether an upgrade request names a Hot Sheet project WebSocket this bridge serves. */
export function isProjectWebSocketPath(requestUrl: string | undefined): boolean {
  if (!requestUrl) return false;
  const { pathname } = new URL(requestUrl, 'http://localhost');
  return (
    pathname === CHANGE_WS_MUX_PATH ||
    pathname === CHANNEL_MUX_PATH ||
    browserSync.test(pathname) ||
    browserRealtime.test(pathname) ||
    browserAttach.test(pathname)
  );
}

function serveChangeMux(
  browser: WebSocket,
  resolveSync: SyncTargetResolver,
  resolveStores: StoreResolver,
  clientBuild: ClientBuildResolver,
  upstreamHeaders?: Record<string, string>,
  remoteOptions: (project: string) => Promise<RemoteUpstreamOptions | undefined> = projectRemoteWebSocketOptions,
): void {
  type Subscription = {
    client: string;
    project: string;
    subscription: number;
    target: string;
    acknowledged: boolean;
    options?: RemoteUpstreamOptions;
  };
  type Group = {
    base: string;
    members: Map<string, Subscription>;
    active?: WebSocket;
    candidate?: WebSocket;
    activeProjects: string;
    legacy: boolean;
    direct: Map<string, WebSocket>;
  };
  const subscriptions = new Map<string, Subscription>();
  const pending = new Map<string, { token: symbol; subscription: number }>();
  const groups = new Map<string, Group>();
  const keyOf = (client: string, project: string) => `${client}\u0000${project}`;
  const send = (message: ChangeWsMessage) => {
    if (browser.readyState !== WebSocket.OPEN) return;
    // Every (re)subscription answer announces the served client build, so a page that outlived a
    // host restart learns of a newer bundle without any polling (HS2-KPJWBK).
    const build = message.type === 'event' ? undefined : clientBuild();
    browser.send(JSON.stringify(build ? { ...message, client_build: build } : message));
  };
  const groupBase = (target: string, client: string, project: string): string => {
    const url = new URL(target);
    url.searchParams.delete('checkout');
    return `${client}\n${url.toString()}${project.startsWith('remote:') ? `\n${project}` : ''}`;
  };
  const ack = (member: Subscription) => {
    if (member.acknowledged) return;
    member.acknowledged = true;
    send({
      version: 2,
      type: 'subscribed',
      client: member.client,
      project: member.project,
      subscription: member.subscription,
    });
  };
  const deliver = (group: Group, raw: WebSocket.RawData) => {
    const data = webSocketRawText(raw);
    let store: string | undefined;
    try {
      const event = JSON.parse(data) as { store?: unknown };
      if (typeof event.store === 'string') store = event.store;
    } catch {
      // An older upstream frame has no routing metadata; preserve its broad delivery.
    }
    const members = [...group.members.values()];
    // Source links can change without replacing the browser subscription. Unknown membership
    // receives the event until the project bridge refreshes its store ids.
    const matched = store
      ? members.filter((member) => {
          const stores = resolveStores(member.project);
          return !stores || stores.includes(store);
        })
      : [];
    // Unknown or newly linked stores keep the old machine-wide delivery semantics.
    for (const member of matched.length ? matched : members)
      if (member.acknowledged)
        send({
          version: 2,
          type: 'event',
          client: member.client,
          project: member.project,
          subscription: member.subscription,
          data,
        });
  };
  const reconcile = (group: Group) => {
    group.candidate?.close();
    group.candidate = undefined;
    if (group.members.size === 0) {
      group.active?.close();
      for (const socket of group.direct.values()) socket.close();
      groups.delete(group.base);
      return;
    }
    if (group.legacy) {
      let waiting = 0;
      for (const member of group.members.values()) {
        const key = keyOf(member.client, member.project);
        if (group.direct.has(key)) continue;
        waiting += 1;
        const socket = new WebSocket(member.target, {
          headers: member.options?.headers ?? upstreamHeaders,
          ...member.options,
        });
        group.direct.set(key, socket);
        socket.on('open', () => {
          if (group.direct.get(key) !== socket) return;
          ack(member);
          waiting -= 1;
          if (waiting === 0) {
            group.active?.close();
            group.active = undefined;
          }
        });
        socket.on('message', (data) => {
          if (group.direct.get(key) === socket && member.acknowledged)
            send({
              version: 2,
              type: 'event',
              client: member.client,
              project: member.project,
              subscription: member.subscription,
              data: webSocketRawText(data),
            });
        });
        const closed = () => {
          if (group.direct.get(key) !== socket) return;
          group.direct.delete(key);
          if (subscriptions.get(key) === member) {
            group.members.delete(key);
            subscriptions.delete(key);
            send({
              version: 2,
              type: 'closed',
              client: member.client,
              project: member.project,
              subscription: member.subscription,
            });
          }
        };
        socket.on('close', closed);
        socket.on('error', closed);
      }
      if (waiting === 0) {
        group.active?.close();
        group.active = undefined;
      }
      return;
    }
    const members = [...group.members.values()];
    const [first] = members;
    if (!first) return;
    const projects = members
      .map((member) => member.project)
      .sort()
      .join('\u0000');
    if (group.active?.readyState === WebSocket.OPEN && group.activeProjects === projects) {
      for (const member of members) ack(member);
      return;
    }
    const url = new URL(first.target);
    url.searchParams.delete('checkout');
    for (const member of members) {
      const checkout = new URL(member.target).searchParams.get('checkout');
      if (checkout) url.searchParams.append('checkout', checkout);
    }
    const candidate = new WebSocket(url.toString(), {
      headers: first.options?.headers ?? upstreamHeaders,
      ...first.options,
    });
    group.candidate = candidate;
    candidate.on('open', () => {
      if (group.candidate !== candidate) return;
      const previous = group.active;
      group.active = candidate;
      group.activeProjects = projects;
      group.candidate = undefined;
      for (const member of group.members.values()) ack(member);
      previous?.close();
    });
    candidate.on('message', (data) => {
      if (group.active === candidate) deliver(group, data);
    });
    const closed = () => {
      if (group.candidate === candidate) {
        group.candidate = undefined;
        if (members.length > 1) {
          // A pre-multi-checkout server rejects duplicate checkout parameters.
          group.legacy = true;
          reconcile(group);
        } else {
          const member = first;
          const key = keyOf(member.client, member.project);
          if (group.members.get(key) === member) {
            group.members.delete(key);
            subscriptions.delete(key);
            send({
              version: 2,
              type: 'closed',
              client: member.client,
              project: member.project,
              subscription: member.subscription,
            });
          }
        }
      } else if (group.active === candidate) {
        group.active = undefined;
        group.candidate?.close();
        group.candidate = undefined;
        for (const member of group.members.values()) {
          subscriptions.delete(keyOf(member.client, member.project));
          send({
            version: 2,
            type: 'closed',
            client: member.client,
            project: member.project,
            subscription: member.subscription,
          });
        }
        group.members.clear();
        groups.delete(group.base);
      }
    };
    candidate.on('close', closed);
    candidate.on('error', closed);
  };
  const remove = (member: Subscription) => {
    const group = groups.get(groupBase(member.target, member.client, member.project));
    const key = keyOf(member.client, member.project);
    if (!group || group.members.get(key) !== member) return;
    group.members.delete(key);
    subscriptions.delete(key);
    group.direct.get(key)?.close();
    group.direct.delete(key);
    reconcile(group);
  };
  const stopWatchingRevocation = onRemoteProjectSessionClosed((projectId) => {
    for (const member of [...subscriptions.values()]) if (member.project === projectId) remove(member);
  });
  browser.on('message', (raw) => {
    let command: ChangeWsCommand | undefined;
    try {
      const text = webSocketRawText(raw);
      command = parseChangeWsCommand(JSON.parse(text) as unknown);
    } catch {
      // The protocol is versioned and malformed frames never reach an upstream server.
    }
    if (!command) {
      browser.close(1008, 'Invalid change mux command');
      return;
    }
    const { project, client } = command;
    const key = keyOf(client, project);
    if (command.type === 'unsubscribe') {
      if (pending.get(key)?.subscription === command.subscription) pending.delete(key);
      if (subscriptions.get(key)?.subscription === command.subscription) {
        remove(subscriptions.get(key)!);
      }
      return;
    }
    const existing = subscriptions.get(key);
    if (existing) {
      if (existing.subscription === command.subscription) {
        if (existing.acknowledged)
          send({ version: 2, type: 'subscribed', client, project, subscription: command.subscription });
        return;
      }
      remove(existing);
    }
    if (pending.get(key)?.subscription === command.subscription) return;
    const token = Symbol(project);
    pending.set(key, { token, subscription: command.subscription });
    void Promise.resolve()
      .then(() => resolveSync(project, command.client))
      .then(async (target) => {
        if (pending.get(key)?.token !== token) return;
        pending.delete(key);
        if (!target || browser.readyState !== WebSocket.OPEN) {
          send({ version: 2, type: 'closed', client, project, subscription: command.subscription });
          return;
        }
        const options = await remoteOptions(project);
        const member: Subscription = {
          client,
          project,
          subscription: command.subscription,
          target,
          acknowledged: false,
          options,
        };
        subscriptions.set(key, member);
        const base = groupBase(target, client, project);
        let group = groups.get(base);
        if (!group) {
          group = { base, members: new Map(), activeProjects: '', legacy: false, direct: new Map() };
          groups.set(base, group);
        }
        group.members.set(key, member);
        reconcile(group);
      })
      .catch(() => {
        if (pending.get(key)?.token !== token) return;
        pending.delete(key);
        send({ version: 2, type: 'closed', client, project, subscription: command.subscription });
      });
  });
  browser.on('close', () => {
    stopWatchingRevocation();
    pending.clear();
    for (const group of groups.values()) {
      group.active?.close();
      group.candidate?.close();
      for (const socket of group.direct.values()) socket.close();
      group.active = undefined;
      group.candidate = undefined;
      group.members.clear();
      group.direct.clear();
    }
    subscriptions.clear();
    groups.clear();
  });
}

/** A browser project socket path resolved to its authenticated upstream (HS2-BR87BQ). */
interface ResolvedProjectUpstream {
  target: string;
  /** The browser path's pathname, which decides the welcome annotation. */
  pathname: string;
  project: string | undefined;
  remoteOptions: RemoteUpstreamOptions | undefined;
}

/**
 * Resolve a browser project socket path (with its query) the way a direct upgrade does: the target
 * with the server-only credential and checkout scope, plus a remote tab's upstream options. Undefined
 * refuses it. Direct upgrades and the channel mux's virtual sockets share it (HS2-BR87BQ).
 */
async function resolveProjectUpstream(
  requestUrl: string | undefined,
  terminalTarget: TargetResolver,
  syncTarget: SyncTargetResolver,
): Promise<ResolvedProjectUpstream | undefined> {
  const target = await browserProjectWebSocketTarget(requestUrl, terminalTarget, syncTarget);
  if (!target) return undefined;
  const pathname = new URL(requestUrl ?? '/', 'http://localhost').pathname;
  const project = pathname.match(/\/__hotsheet\/project-api\/([^/]+)\//)?.[1];
  const controlId = pathname.match(browserRealtime)?.[2];
  const remoteOptions = project
    ? await projectRemoteWebSocketOptions(
        decodeURIComponent(project),
        controlId ? { id: controlId, upstream: target } : undefined,
      )
    : undefined;
  if (controlId && !remoteOptions) return undefined;
  return { target, pathname, project, remoteOptions };
}

/** The browser end of a piped project socket: a real browser socket or a channel mux virtual socket. */
interface ProjectSocketPeer {
  /** The upstream accepted the socket. */
  open?: () => void;
  send(data: WebSocket.RawData | string, binary: boolean): void;
  close(code?: unknown, reason?: unknown): void;
}

/**
 * Pipe one resolved project socket to its upstream. Frames the browser sends before the upstream
 * opens wait for it; a channel's first upstream frame is its `welcome`, which names the served client
 * build (HS2-00JF6R); a revoked remote session closes both ends. Returns the browser-facing half.
 */
function pipeProjectUpstream(
  resolved: ResolvedProjectUpstream,
  options: { upstreamHeaders?: Record<string, string> | undefined; clientBuild: ClientBuildResolver },
  peer: ProjectSocketPeer,
): { send: (data: WebSocket.RawData | string, binary: boolean) => void; close: () => void } {
  const { project, remoteOptions } = resolved;
  const upstream = new WebSocket(resolved.target, {
      headers: remoteOptions?.headers ?? options.upstreamHeaders,
      ...remoteOptions,
    }),
    pending: Array<{ data: WebSocket.RawData | string; binary: boolean }> = [];
  // A channel's first frame is its `welcome`; only that one is read, to name the build.
  let awaitingWelcome = browserRealtime.test(resolved.pathname),
    closed = false;
  const closeUpstream = () => {
    if (closed) return;
    closed = true;
    stopWatchingRevocation();
    if (upstream.readyState === WebSocket.OPEN || upstream.readyState === WebSocket.CONNECTING) upstream.close();
  };
  const stopWatchingRevocation =
    project && remoteOptions
      ? onRemoteProjectSessionClosed((revoked) => {
          if (revoked === decodeURIComponent(project)) {
            peer.close();
            closeUpstream();
          }
        })
      : () => undefined;
  upstream.on('open', () => {
    for (const frame of pending.splice(0)) upstream.send(frame.data, { binary: frame.binary });
    peer.open?.();
  });
  upstream.on('message', (data, binary) => {
    if (awaitingWelcome && !binary) {
      awaitingWelcome = false;
      const welcome = withRealtimeClientBuild(webSocketRawText(data), options.clientBuild());
      if (welcome !== undefined) {
        peer.send(welcome, false);
        return;
      }
    }
    peer.send(data, binary);
  });
  const closePeer = (code?: unknown, reason?: unknown) => {
    stopWatchingRevocation();
    peer.close(code, reason);
  };
  upstream.on('close', closePeer);
  upstream.on('error', closePeer);
  return {
    send: (data, binary) => {
      if (closed) return;
      if (upstream.readyState === WebSocket.OPEN) upstream.send(data, { binary });
      else if (upstream.readyState === WebSocket.CONNECTING) pending.push({ data, binary });
    },
    close: closeUpstream,
  };
}

/**
 * The bridge half of the channel mux (HS2-BR87BQ, docs/40 §40.20): one browser socket carries many
 * virtual channel sockets. Each `open` names the path a direct channel upgrade would use and is
 * resolved and piped exactly like one, with its own upstream, so the tab's checkout scope, presence
 * lease and remote session checks are unchanged. Nothing is sent on a closed socket.
 */
function serveChannelMux(
  browser: WebSocket,
  resolve: (path: string) => Promise<ResolvedProjectUpstream | undefined>,
  options: { upstreamHeaders?: Record<string, string> | undefined; clientBuild: ClientBuildResolver },
): void {
  type Virtual = { upstream?: ReturnType<typeof pipeProjectUpstream>; pending: string[]; ended: boolean };
  const sockets = new Map<number, Virtual>();
  let browserClosed = false;
  const reply = (message: ChannelMuxMessage) => {
    if (!browserClosed && browser.readyState === WebSocket.OPEN) browser.send(JSON.stringify(message));
  };
  const end = (id: number, virtual: Virtual, code?: unknown, reason?: unknown) => {
    if (virtual.ended) return;
    virtual.ended = true;
    if (sockets.get(id) === virtual) sockets.delete(id);
    virtual.upstream?.close();
    const relayed = relayableCloseCode(code);
    reply({
      version: 1,
      type: 'closed',
      id,
      ...(relayed === undefined
        ? {}
        : {
            code: relayed,
            reason:
              typeof reason === 'string'
                ? reason
                : reason instanceof Uint8Array
                  ? new TextDecoder().decode(reason)
                  : '',
          }),
    });
  };
  browser.on('message', (raw) => {
    let command: ChannelMuxCommand | undefined;
    try {
      command = parseChannelMuxCommand(JSON.parse(webSocketRawText(raw)) as unknown);
    } catch {
      // Versioned frames only; a malformed one never reaches an upstream server.
    }
    if (!command) {
      browser.close(1008, 'Invalid channel mux command');
      return;
    }
    const { id } = command;
    if (command.type === 'send') {
      const virtual = sockets.get(id);
      if (!virtual || virtual.ended) return;
      if (virtual.upstream) virtual.upstream.send(command.data, false);
      else virtual.pending.push(command.data);
      return;
    }
    if (command.type === 'close') {
      const virtual = sockets.get(id);
      if (!virtual) return;
      virtual.ended = true;
      sockets.delete(id);
      virtual.upstream?.close();
      return;
    }
    if (sockets.has(id)) return;
    const virtual: Virtual = { pending: [], ended: false };
    if (sockets.size >= CHANNEL_MUX_MAX_SOCKETS) {
      end(id, virtual);
      return;
    }
    sockets.set(id, virtual);
    void resolve(command.path)
      .then((resolved) => {
        if (virtual.ended || browserClosed) return;
        if (!resolved) {
          // The same refusal a direct upgrade gets (no session, unreachable server, HS2-CNWHW3).
          end(id, virtual);
          return;
        }
        virtual.upstream = pipeProjectUpstream(resolved, options, {
          open: () => {
            if (!virtual.ended) reply({ version: 1, type: 'opened', id });
          },
          // Channel frames are JSON text; a binary frame is not part of the protocol.
          send: (data, binary) => {
            if (virtual.ended || binary) return;
            reply({ version: 1, type: 'message', id, data: typeof data === 'string' ? data : webSocketRawText(data) });
          },
          close: (code, reason) => {
            end(id, virtual, code, reason);
          },
        });
        for (const data of virtual.pending.splice(0)) virtual.upstream.send(data, false);
      })
      .catch(() => {
        end(id, virtual);
      });
  });
  const closeAll = () => {
    if (browserClosed) return;
    browserClosed = true;
    for (const virtual of sockets.values()) {
      virtual.ended = true;
      virtual.upstream?.close();
    }
    sockets.clear();
  };
  browser.on('close', closeAll);
  browser.on('error', closeAll);
}

function refuseUpgrade(socket: Duplex): void {
  socket.end('HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
}

export function installProjectWebSocketBridge(
  server: {
    httpServer?: {
      on(event: 'upgrade', listener: (request: IncomingMessage, socket: Duplex, head: Buffer) => void): unknown;
    } | null;
  },
  resolveTerminal: TargetResolver = projectTerminalWebSocketUrl,
  resolveSync: SyncTargetResolver = projectChangeWebSocketUrl,
  resolveStores: StoreResolver = projectChangeStoreIds,
  clientBuild: ClientBuildResolver = () => undefined,
): void {
  const browserServer = new WebSocketServer({ noServer: true });
  server.httpServer?.on('upgrade', (request, socket, head) => {
    // Another upgrade handler (Vite's HMR socket) owns every other path.
    if (!isProjectWebSocketPath(request.url)) return;
    // Node's HTTP server drops its own socket error handler when it hands an upgrade off. A browser
    // that resets the connection while the target is still resolving (a test closing its page, a
    // tab reload) then emitted an unhandled 'error' that crashed the whole dev server, failing every
    // later browser test with ERR_CONNECTION_REFUSED (HS2-D95TXJ). Own the socket's errors from here.
    socket.on('error', () => {
      socket.destroy();
    });
    void (async () => {
      let syncTarget = resolveSync,
        terminalTarget = resolveTerminal;
      const remote = remoteBrowserAuthRequired();
      const upstreamHeaders =
        remote && request.headers.cookie && request.headers.origin
          ? { cookie: request.headers.cookie, origin: request.headers.origin }
          : undefined;
      if (remote) {
        const sameOrigin =
          upstreamHeaders && request.headers.host && new URL(upstreamHeaders.origin).host === request.headers.host;
        if (!sameOrigin) {
          socket.end('HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
          return;
        }
        const checked = await browserAuthRequest(
          '/remote-auth/me',
          new Request('http://bridge.invalid/remote-auth/me', {
            headers: upstreamHeaders,
          }),
        );
        if (!checked.ok) {
          socket.end('HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
          return;
        }
        // A cross-server tab rides this host owner's peer credentials: without the local grant
        // its projects resolve to nothing, so the socket is refused or the subscription closed
        // (HS2-F04J42).
        const device: unknown = await checked.json().catch(() => undefined);
        if (!(typeof device === 'object' && device !== null && (device as { local?: unknown }).local === true)) {
          syncTarget = hideRemoteProjects(resolveSync);
          terminalTarget = hideRemoteProjects(resolveTerminal);
        }
      }
      if (socket.destroyed) return;
      if (new URL(request.url ?? '/', 'http://localhost').pathname === CHANGE_WS_MUX_PATH) {
        browserServer.handleUpgrade(request, socket, head, (browser) => {
          serveChangeMux(browser, syncTarget, resolveStores, clientBuild, upstreamHeaders);
        });
        return;
      }
      if (new URL(request.url ?? '/', 'http://localhost').pathname === CHANNEL_MUX_PATH) {
        browserServer.handleUpgrade(request, socket, head, (browser) => {
          serveChannelMux(browser, (path) => resolveProjectUpstream(path, terminalTarget, syncTarget), {
            upstreamHeaders,
            clientBuild,
          });
        });
        return;
      }
      void resolveProjectUpstream(request.url, terminalTarget, syncTarget)
        .then((resolved) => {
          if (!resolved) {
            // A Hot Sheet path the bridge cannot resolve (no open session, unreachable server) used to
            // be left pending forever, so the browser waited out its handshake timeout on each retry;
            // refuse it at once instead (HS2-CNWHW3).
            refuseUpgrade(socket);
            return;
          }
          if (socket.destroyed) return;
          browserServer.handleUpgrade(request, socket, head, (browser) => {
            const upstream = pipeProjectUpstream(
              resolved,
              { upstreamHeaders, clientBuild },
              {
                send: (data, binary) => {
                  if (browser.readyState === WebSocket.OPEN) browser.send(data, { binary });
                },
                // A terminal's ended close code reaches the browser, so it stops reattaching (HS2-QWT94V).
                close: (code, reason) => {
                  if (browser.readyState === WebSocket.OPEN) closeLikeUpstream(browser, code, reason);
                },
              },
            );
            browser.on('message', (data, binary) => {
              upstream.send(data, binary);
            });
            browser.on('close', upstream.close);
            browser.on('error', upstream.close);
          });
        })
        .catch(() => {
          socket.destroy();
        });
    })().catch(() => {
      socket.destroy();
    });
  });
}

/** Backward-compatible adapter for existing callers that only customize terminal resolution. */
export function installTerminalWebSocketBridge(
  server: Parameters<typeof installProjectWebSocketBridge>[0],
  resolveTarget: TargetResolver = projectTerminalWebSocketUrl,
): void {
  installProjectWebSocketBridge(server, resolveTarget);
}
