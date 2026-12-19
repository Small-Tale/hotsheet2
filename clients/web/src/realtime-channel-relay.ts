/**
 * Cross-tab channel sockets (HS2-BR87BQ, docs/40 §40.20). The page relays each channel socket to the
 * change-stream SharedWorker (HS2-NP7R42), whose hub opens it as a virtual socket on one shared channel
 * mux per web host. Tabs of one origin therefore share one browser socket, while every tab keeps its own
 * `RealtimeChannel`, cursor, ledger, checkout scope and presence (each virtual socket names the tab's
 * own path, so the bridge gives it the tab's own upstream).
 *
 * Nothing runs at import time. The page holds a worker port, its heartbeat timer and its `pagehide`
 * listener only while at least one relayed socket is open.
 */
import {
  CHANGE_STREAM_HEARTBEAT_IDLE_MS,
  CHANGE_STREAM_HEARTBEAT_INTERVAL_MS,
  CHANGE_STREAM_HEARTBEAT_TYPE,
} from './change-stream-protocol';
import type { RealtimeSocket } from './realtime-channel';
import { channelCloseEvent, type ChannelSocketMultiplexer, isChannelMuxSocketPath } from './realtime-channel-mux';

/** Page to worker. */
export type ChannelRelayRequest =
  | { type: 'channel-open'; id: number; muxUrl: string; path: string; directUrl: string }
  | { type: 'channel-send'; id: number; data: string }
  | { type: 'channel-close'; id: number };

/** Worker to page. */
export type ChannelRelayEvent =
  | { type: 'channel-opened'; id: number }
  | { type: 'channel-message'; id: number; data: string }
  | { type: 'channel-closed'; id: number; code?: number; reason?: string };

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const isId = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) > 0;
const isSocketUrl = (value: unknown): value is string => {
  if (typeof value !== 'string') return false;
  try {
    const protocol = new URL(value).protocol;
    return protocol === 'ws:' || protocol === 'wss:';
  } catch {
    return false;
  }
};

export function parseChannelRelayRequest(value: unknown): ChannelRelayRequest | undefined {
  if (!isRecord(value) || !isId(value.id)) return undefined;
  if (
    value.type === 'channel-open' &&
    isSocketUrl(value.muxUrl) &&
    typeof value.path === 'string' &&
    isChannelMuxSocketPath(value.path) &&
    isSocketUrl(value.directUrl)
  )
    return { type: 'channel-open', id: value.id, muxUrl: value.muxUrl, path: value.path, directUrl: value.directUrl };
  if (value.type === 'channel-send' && typeof value.data === 'string')
    return { type: 'channel-send', id: value.id, data: value.data };
  if (value.type === 'channel-close') return { type: 'channel-close', id: value.id };
  return undefined;
}

export function parseChannelRelayEvent(value: unknown): ChannelRelayEvent | undefined {
  if (!isRecord(value) || !isId(value.id)) return undefined;
  if (value.type === 'channel-opened') return { type: 'channel-opened', id: value.id };
  if (value.type === 'channel-message' && typeof value.data === 'string')
    return { type: 'channel-message', id: value.id, data: value.data };
  if (value.type === 'channel-closed')
    return {
      type: 'channel-closed',
      id: value.id,
      ...(Number.isSafeInteger(value.code) ? { code: value.code as number } : {}),
      ...(typeof value.reason === 'string' ? { reason: value.reason } : {}),
    };
  return undefined;
}

const OPEN = 1;
const CLOSED = 3;

/**
 * The worker half for one port: opens each relayed socket on the shared multiplexer for its web host
 * and forwards its frames. `dispose` (the tab left or went quiet) closes every socket of the port.
 */
export function createChannelRelayPort(
  post: (event: ChannelRelayEvent) => void,
  muxFor: (muxUrl: string) => Pick<ChannelSocketMultiplexer, 'open'>,
) {
  const sockets = new Map<number, RealtimeSocket>();
  const detach = (socket: RealtimeSocket) => {
    socket.onopen = socket.onmessage = socket.onclose = socket.onerror = null;
  };
  return {
    /** Handle one port message; false when it is not a relay request. */
    handle(data: unknown): boolean {
      const request = parseChannelRelayRequest(data);
      if (!request) return false;
      const { id } = request;
      if (request.type === 'channel-open') {
        if (sockets.has(id)) return true;
        const socket = muxFor(request.muxUrl).open(request.path, request.directUrl);
        sockets.set(id, socket);
        socket.onopen = () => {
          if (sockets.get(id) === socket) post({ type: 'channel-opened', id });
        };
        socket.onmessage = (event) => {
          if (sockets.get(id) === socket) post({ type: 'channel-message', id, data: String(event.data) });
        };
        socket.onerror = () => undefined;
        socket.onclose = (event) => {
          if (sockets.get(id) !== socket) return;
          sockets.delete(id);
          detach(socket);
          post({
            type: 'channel-closed',
            id,
            ...(typeof event.code === 'number' ? { code: event.code } : {}),
            ...(typeof event.reason === 'string' && event.reason ? { reason: event.reason } : {}),
          });
        };
        return true;
      }
      const socket = sockets.get(id);
      if (!socket) return true;
      if (request.type === 'channel-send') {
        // Never send on a socket that is not open.
        if (socket.readyState === OPEN) socket.send(request.data);
        return true;
      }
      sockets.delete(id);
      detach(socket);
      socket.close();
      return true;
    },
    dispose(): void {
      const open = [...sockets.values()];
      sockets.clear();
      for (const socket of open) {
        detach(socket);
        socket.close();
      }
    },
    get size(): number {
      return sockets.size;
    },
  };
}

/** The parts of a SharedWorker connection the page uses. */
export interface ChannelRelayPort {
  postMessage(message: unknown): void;
  /** Port messages. */
  onMessage(listener: (data: unknown) => void): void;
  /** The worker failed to start or crashed. */
  onError(listener: () => void): void;
  close(): void;
}

export interface SharedChannelSocketsOptions {
  /** A new connection to the shared worker, or undefined when none can be made. */
  connect: () => ChannelRelayPort | undefined;
  /** The per-tab socket for a channel when the shared worker is unavailable. */
  fallback: (route: { muxUrl: string; path: string }, directUrl: string) => RealtimeSocket;
  now?: () => number;
  setInterval?: (callback: () => void, ms: number) => unknown;
  clearInterval?: (timer: unknown) => void;
  /** Registers the page's `pagehide` listener; returns its removal. Defaults to `window`'s. */
  onPageHide?: (listener: () => void) => () => void;
  heartbeatIntervalMs?: number;
  idleMs?: number;
  /** Consecutive failed worker sessions before the page keeps its sockets to itself. */
  maxFailures?: number;
}

/** A relayed channel socket: a `RealtimeSocket` whose frames go through the shared worker. */
class RelayedChannelSocket implements RealtimeSocket {
  readyState = 0;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;

  constructor(
    readonly id: number,
    private readonly owner: { post(request: ChannelRelayRequest): void; remove(socket: RelayedChannelSocket): void },
  ) {}

  opened(): void {
    if (this.readyState !== 0) return;
    this.readyState = OPEN;
    this.onopen?.(new Event('open'));
  }

  message(data: string): void {
    if (this.readyState === OPEN) this.onmessage?.(new MessageEvent('message', { data }));
  }

  ended(code = 1006, reason = ''): void {
    if (this.readyState === CLOSED) return;
    this.readyState = CLOSED;
    this.onclose?.(channelCloseEvent(code, reason));
  }

  send(data: string): void {
    if (this.readyState === OPEN) this.owner.post({ type: 'channel-send', id: this.id, data });
  }

  close(): void {
    if (this.readyState === CLOSED) return;
    this.owner.remove(this);
    this.ended(1000, '');
  }
}

/**
 * The page half: channel sockets relayed through the shared worker, with a per-tab fallback when the
 * worker cannot be reached. A worker that stops answering heartbeats (a crash) closes every relayed
 * socket, so each channel reconnects, through a new worker connection, and resumes from its cursor.
 */
export function createSharedChannelSockets(options: SharedChannelSocketsOptions) {
  const now = options.now ?? Date.now;
  const every = options.setInterval ?? ((callback: () => void, ms: number) => globalThis.setInterval(callback, ms));
  const stopEvery =
    options.clearInterval ??
    ((timer: unknown) => {
      globalThis.clearInterval(timer as ReturnType<typeof globalThis.setInterval>);
    });
  const onPageHide =
    options.onPageHide ??
    ((listener: () => void) => {
      const handler = (event: PageTransitionEvent) => {
        if (!event.persisted) listener();
      };
      window.addEventListener('pagehide', handler);
      return () => {
        window.removeEventListener('pagehide', handler);
      };
    });
  const heartbeatMs = options.heartbeatIntervalMs ?? CHANGE_STREAM_HEARTBEAT_INTERVAL_MS;
  const idleMs = options.idleMs ?? CHANGE_STREAM_HEARTBEAT_IDLE_MS;
  const maxFailures = options.maxFailures ?? 3;
  type Session = {
    port: ChannelRelayPort;
    sockets: Map<number, RelayedChannelSocket>;
    lastHeartbeat: number;
    timer: unknown;
    stopPageHide: () => void;
  };
  let session: Session | undefined;
  let failures = 0;
  let nextId = 1;

  const close = (current: Session, dispose: boolean) => {
    if (session !== current) return;
    session = undefined;
    stopEvery(current.timer);
    current.stopPageHide();
    if (dispose) {
      try {
        current.port.postMessage({ type: 'dispose' });
      } catch {
        // A port whose worker is gone cannot be told; its sweep disposes it.
      }
    }
    current.port.close();
  };
  /** The worker stopped answering or failed: its sockets end and their channels reconnect. */
  const fail = (current: Session) => {
    if (session !== current) return;
    failures += 1;
    close(current, true);
    const sockets = [...current.sockets.values()];
    current.sockets.clear();
    for (const socket of sockets) socket.ended();
  };
  const start = (): Session | undefined => {
    let port: ChannelRelayPort | undefined;
    try {
      port = options.connect();
    } catch {
      port = undefined;
    }
    if (!port) {
      failures = maxFailures;
      return undefined;
    }
    const current: Session = {
      port,
      sockets: new Map(),
      lastHeartbeat: now(),
      timer: undefined,
      stopPageHide: () => undefined,
    };
    session = current;
    port.onMessage((data) => {
      if (session !== current) return;
      if (isRecord(data) && data.type === CHANGE_STREAM_HEARTBEAT_TYPE) {
        current.lastHeartbeat = now();
        failures = 0;
        return;
      }
      const event = parseChannelRelayEvent(data);
      const socket = event && current.sockets.get(event.id);
      if (!event || !socket) return;
      if (event.type === 'channel-opened') socket.opened();
      else if (event.type === 'channel-message') socket.message(event.data);
      else {
        current.sockets.delete(event.id);
        socket.ended(event.code, event.reason);
        if (!current.sockets.size) close(current, true);
      }
    });
    port.onError(() => {
      fail(current);
    });
    current.timer = every(() => {
      if (now() - current.lastHeartbeat > idleMs) {
        fail(current);
        return;
      }
      current.port.postMessage({ type: CHANGE_STREAM_HEARTBEAT_TYPE });
    }, heartbeatMs);
    // A closing tab tells the worker at once, so its sockets and presence end with it.
    current.stopPageHide = onPageHide(() => {
      close(current, true);
    });
    port.postMessage({ type: CHANGE_STREAM_HEARTBEAT_TYPE });
    return current;
  };
  const owner = (current: Session) => ({
    post: (request: ChannelRelayRequest) => {
      if (session === current) current.port.postMessage(request);
    },
    remove: (socket: RelayedChannelSocket) => {
      if (current.sockets.get(socket.id) !== socket) return;
      current.sockets.delete(socket.id);
      if (session !== current) return;
      current.port.postMessage({ type: 'channel-close', id: socket.id } satisfies ChannelRelayRequest);
      if (!current.sockets.size) close(current, true);
    },
  });

  return {
    open(route: { muxUrl: string; path: string }, directUrl: string): RealtimeSocket {
      if (failures >= maxFailures) return options.fallback(route, directUrl);
      const current = session ?? start();
      if (!current) return options.fallback(route, directUrl);
      const socket = new RelayedChannelSocket(nextId++, owner(current));
      current.sockets.set(socket.id, socket);
      current.port.postMessage({
        type: 'channel-open',
        id: socket.id,
        muxUrl: route.muxUrl,
        path: route.path,
        directUrl,
      } satisfies ChannelRelayRequest);
      return socket;
    },
    /** Whether a worker connection is held (tests and diagnostics). */
    get connected(): boolean {
      return session !== undefined;
    },
  };
}
