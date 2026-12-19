/**
 * Channel sockets that share one browser WebSocket per web host (HS2-BR87BQ, docs/40 §40.20).
 *
 * A page that follows several projects holds a `tickets` and a `host` channel per project and a
 * `terminal` channel per server. Each used to be its own browser socket. This multiplexer carries
 * them all as virtual sockets over one bridge socket, the way the legacy change stream's
 * `ChangeWebSocketMultiplexer` carries its projects (HS2-QJR1K6). The bridge resolves and pipes each
 * virtual socket exactly as it would the same direct `/rt/{channel}/ws` upgrade, with its own
 * upstream, so the checkout scope and the presence lease stay the tab's own. Every channel keeps its
 * own `RealtimeChannel`, cursor and reconnect: the only shared thing is the browser connection.
 *
 * Nothing runs at import time. The bridge socket opens with the first virtual socket and closes with
 * the last one.
 */
import type { RealtimeSocket } from './realtime-channel';

/** The bridge endpoint. Separate from the legacy `/__hotsheet/change-mux/ws`, which HS2-AD0BXV removes. */
export const CHANNEL_MUX_PATH = '/__hotsheet/channel-mux/ws';
export const CHANNEL_MUX_VERSION = 1;
/** Upper bound on the virtual sockets one bridge socket carries; the bridge closes any beyond it. */
export const CHANNEL_MUX_MAX_SOCKETS = 256;
/** A channel socket path the bridge serves through the mux (the same paths as a direct upgrade). */
export const CHANNEL_MUX_SOCKET_PATH =
  /^\/__hotsheet\/project-api\/([^/]+)\/(?:terminal-control\/([^/]+)\/)?rt\/(tickets|host|terminal)\/ws$/;

/** Browser to bridge. `path` is the direct socket's path and query, which the bridge resolves. */
export type ChannelMuxCommand =
  | { version: 1; type: 'open'; id: number; path: string }
  | { version: 1; type: 'send'; id: number; data: string }
  | { version: 1; type: 'close'; id: number };

/** Bridge to browser. `closed` may name the upstream's close code and reason. */
export type ChannelMuxMessage =
  | { version: 1; type: 'opened'; id: number }
  | { version: 1; type: 'message'; id: number; data: string }
  | { version: 1; type: 'closed'; id: number; code?: number; reason?: string };

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const isId = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) > 0;

/** Whether `path` (pathname and optional query) names a channel socket the mux may carry. */
export function isChannelMuxSocketPath(path: string): boolean {
  try {
    const url = new URL(path, 'http://localhost');
    // A path, never an address: `//elsewhere/…` would name another host.
    return path.startsWith('/') && url.host === 'localhost' && CHANNEL_MUX_SOCKET_PATH.test(url.pathname);
  } catch {
    return false;
  }
}

export function parseChannelMuxCommand(value: unknown): ChannelMuxCommand | undefined {
  if (!isRecord(value) || value.version !== CHANNEL_MUX_VERSION || !isId(value.id)) return undefined;
  if (value.type === 'open' && typeof value.path === 'string' && isChannelMuxSocketPath(value.path))
    return { version: 1, type: 'open', id: value.id, path: value.path };
  if (value.type === 'send' && typeof value.data === 'string')
    return { version: 1, type: 'send', id: value.id, data: value.data };
  if (value.type === 'close') return { version: 1, type: 'close', id: value.id };
  return undefined;
}

export function parseChannelMuxMessage(value: unknown): ChannelMuxMessage | undefined {
  if (!isRecord(value) || value.version !== CHANNEL_MUX_VERSION || !isId(value.id)) return undefined;
  if (value.type === 'opened') return { version: 1, type: 'opened', id: value.id };
  if (value.type === 'message' && typeof value.data === 'string')
    return { version: 1, type: 'message', id: value.id, data: value.data };
  if (value.type === 'closed')
    return {
      version: 1,
      type: 'closed',
      id: value.id,
      ...(Number.isSafeInteger(value.code) ? { code: value.code as number } : {}),
      ...(typeof value.reason === 'string' ? { reason: value.reason } : {}),
    };
  return undefined;
}

/**
 * The mux socket URL and the virtual socket path for a direct channel socket URL, or undefined when
 * the URL is not a channel socket of the page's own web host (a server reached without the bridge).
 */
export function channelMuxRoute(directUrl: string, pageHref: string): { muxUrl: string; path: string } | undefined {
  let direct: URL, page: URL;
  try {
    direct = new URL(directUrl);
    page = new URL(pageHref);
  } catch {
    return undefined;
  }
  if (direct.host !== page.host || !CHANNEL_MUX_SOCKET_PATH.test(direct.pathname)) return undefined;
  const mux = new URL(CHANNEL_MUX_PATH, page);
  mux.protocol = page.protocol === 'https:' ? 'wss:' : 'ws:';
  return { muxUrl: mux.href, path: `${direct.pathname}${direct.search}` };
}

/** The parts of a browser WebSocket the multiplexer uses for its bridge socket. */
export interface ChannelMuxBridgeSocket {
  readonly readyState: number;
  addEventListener(type: 'open' | 'error', listener: () => void): void;
  addEventListener(type: 'close', listener: (event: { code?: number; reason?: string }) => void): void;
  addEventListener(type: 'message', listener: (event: { data: unknown }) => void): void;
  send(data: string): void;
  close(code?: number, reason?: string): void;
}

type OpenBridge = (url: string) => ChannelMuxBridgeSocket;
type OpenDirect = (url: string) => RealtimeSocket;

const CONNECTING = 0;
const OPEN = 1;
const CLOSED = 3;

/** A virtual channel socket: a `RealtimeSocket` whose frames ride the bridge socket. */
class VirtualChannelSocket implements RealtimeSocket {
  readyState = CONNECTING;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  private direct: RealtimeSocket | undefined;

  constructor(
    readonly id: number,
    readonly path: string,
    readonly directUrl: string,
    private readonly owner: ChannelSocketMultiplexer,
  ) {}

  opened(): void {
    if (this.readyState !== CONNECTING) return;
    this.readyState = OPEN;
    this.onopen?.(new Event('open'));
  }

  message(data: string): void {
    if (this.readyState !== OPEN) return;
    this.onmessage?.(new MessageEvent('message', { data }));
  }

  ended(code = 1006, reason = ''): void {
    if (this.readyState === CLOSED) return;
    this.readyState = CLOSED;
    this.onclose?.(channelCloseEvent(code, reason));
  }

  /** The bridge cannot carry the mux: use the channel's own socket instead (HS2-QJR1K6's fallback). */
  useDirect(openDirect: OpenDirect): void {
    if (this.readyState === CLOSED || this.direct) return;
    let direct: RealtimeSocket;
    try {
      direct = openDirect(this.directUrl);
    } catch {
      this.onerror?.(new Event('error'));
      this.ended();
      return;
    }
    this.direct = direct;
    direct.onopen = () => {
      this.opened();
    };
    direct.onmessage = (event) => {
      this.message(String(event.data));
    };
    direct.onerror = (event) => this.onerror?.(event);
    direct.onclose = (event) => {
      this.ended(event.code, event.reason);
    };
  }

  send(data: string): void {
    // Never send on a socket that is not open (WebKit throws or drops it, HS2-BR87BQ).
    if (this.readyState !== OPEN) return;
    if (this.direct) {
      if (this.direct.readyState === OPEN) this.direct.send(data);
      return;
    }
    this.owner.send({ version: 1, type: 'send', id: this.id, data });
  }

  close(): void {
    if (this.readyState === CLOSED) return;
    const direct = this.direct;
    this.direct = undefined;
    if (direct) {
      direct.onopen = direct.onmessage = direct.onclose = direct.onerror = null;
      direct.close();
    }
    this.owner.remove(this);
    this.ended(1000, '');
  }
}

/** A `CloseEvent` where the environment has one (browsers), a plain event with the fields otherwise. */
export function channelCloseEvent(code: number, reason: string): CloseEvent {
  if (typeof CloseEvent === 'function') return new CloseEvent('close', { code, reason });
  return Object.assign(new Event('close'), { code, reason, wasClean: code === 1000 });
}

/** One bridge socket carrying every virtual channel socket of one web host. */
export class ChannelSocketMultiplexer {
  private bridge: ChannelMuxBridgeSocket | undefined;
  private readonly sockets = new Map<number, VirtualChannelSocket>();
  /** The bridge answered with a valid frame at least once. */
  private supported = false;
  /** The bridge does not carry the mux: every socket goes direct from now on. */
  private unavailable = false;
  private nextId = 1;

  constructor(
    private readonly url: string,
    private readonly openBridge: OpenBridge,
    private readonly openDirect: OpenDirect,
    private readonly openTimeoutMs = 1_500,
  ) {}

  /** Virtual sockets currently open or opening (diagnostics and tests). */
  get size(): number {
    return this.sockets.size;
  }

  /** Whether the bridge socket is currently held. */
  get connected(): boolean {
    return this.bridge !== undefined;
  }

  /** Open a virtual socket for the direct channel socket at `directUrl`, whose path is `path`. */
  open(path: string, directUrl: string): RealtimeSocket {
    if (this.unavailable) return this.openDirect(directUrl);
    const socket = new VirtualChannelSocket(this.nextId++, path, directUrl, this);
    this.sockets.set(socket.id, socket);
    if (this.bridge?.readyState === OPEN) this.send({ version: 1, type: 'open', id: socket.id, path });
    else this.connect();
    return socket;
  }

  /** @internal A virtual socket closed itself. */
  remove(socket: VirtualChannelSocket): void {
    if (this.sockets.get(socket.id) !== socket) return;
    this.sockets.delete(socket.id);
    this.send({ version: 1, type: 'close', id: socket.id });
    if (!this.sockets.size) {
      const bridge = this.bridge;
      this.bridge = undefined;
      bridge?.close();
    }
  }

  /** @internal Send one command, only while the bridge socket is open. */
  send(command: ChannelMuxCommand): void {
    if (this.bridge?.readyState !== OPEN) return;
    this.bridge.send(JSON.stringify(command));
  }

  private connect(): void {
    if (this.bridge || !this.sockets.size) return;
    let bridge: ChannelMuxBridgeSocket;
    try {
      bridge = this.openBridge(this.url);
    } catch {
      this.fallback();
      return;
    }
    this.bridge = bridge;
    // An older bridge leaves the upgrade unanswered: go direct rather than wait out the browser.
    const openTimer = globalThis.setTimeout(() => {
      if (this.bridge === bridge && bridge.readyState === CONNECTING) this.fallback();
    }, this.openTimeoutMs);
    bridge.addEventListener('open', () => {
      globalThis.clearTimeout(openTimer);
      if (this.bridge !== bridge) return;
      for (const socket of this.sockets.values())
        this.send({ version: 1, type: 'open', id: socket.id, path: socket.path });
    });
    bridge.addEventListener('message', (event) => {
      if (this.bridge !== bridge) return;
      let message: ChannelMuxMessage | undefined;
      try {
        message = parseChannelMuxMessage(JSON.parse(String(event.data)));
      } catch {
        // A malformed frame is a broken bridge contract, not a channel frame.
      }
      if (!message) {
        this.drop(bridge);
        return;
      }
      this.supported = true;
      const socket = this.sockets.get(message.id);
      if (!socket) return;
      if (message.type === 'opened') socket.opened();
      else if (message.type === 'message') socket.message(message.data);
      else {
        this.sockets.delete(socket.id);
        socket.ended(message.code, message.reason);
      }
    });
    bridge.addEventListener('error', () => {
      // The close event completes the transition.
    });
    bridge.addEventListener('close', () => {
      globalThis.clearTimeout(openTimer);
      if (this.bridge !== bridge) return;
      this.bridge = undefined;
      // A bridge that never carried the mux sends its sockets direct; one that did is reconnected.
      this.fallback();
    });
  }

  /** A broken bridge contract: see {@link fallback}. */
  private drop(bridge: ChannelMuxBridgeSocket): void {
    if (this.bridge === bridge) this.fallback();
  }

  private endAll(): void {
    const sockets = [...this.sockets.values()];
    this.sockets.clear();
    for (const socket of sockets) socket.ended();
  }

  private fallback(): void {
    const bridge = this.bridge;
    this.bridge = undefined;
    bridge?.close();
    // A bridge that carried the mux before is having an outage (a host restart): each channel backs
    // off and reconnects through it, as it would on its own socket.
    if (this.supported) {
      this.endAll();
      return;
    }
    this.unavailable = true;
    const sockets = [...this.sockets.values()];
    this.sockets.clear();
    for (const socket of sockets) socket.useDirect(this.openDirect);
  }
}

/** One multiplexer per mux URL (one per web host). */
export function createChannelSocketMultiplexers(
  openBridge: OpenBridge = (url) => new WebSocket(url),
  openDirect: OpenDirect = (url) => new WebSocket(url),
) {
  const byUrl = new Map<string, ChannelSocketMultiplexer>();
  return Object.assign(
    (muxUrl: string): ChannelSocketMultiplexer => {
      let mux = byUrl.get(muxUrl);
      if (!mux) {
        mux = new ChannelSocketMultiplexer(muxUrl, openBridge, openDirect);
        byUrl.set(muxUrl, mux);
      }
      return mux;
    },
    {
      /** Visit every multiplexer made so far (diagnostics and tests). */
      each(visit: (mux: ChannelSocketMultiplexer) => void): void {
        for (const mux of byUrl.values()) visit(mux);
      },
    },
  );
}
