/**
 * One real-time channel connection (HS2-78H260, docs/40-realtime-channels.md). Surfaces subscribe
 * to topics while they are visible; the channel holds a WebSocket only while some topic is
 * subscribed, and falls back to the channel's genuine long poll only when the WebSocket cannot
 * connect. Reconnects use the shared bounded backoff and resume from the cursor, so must-deliver
 * messages are never lost; a `reset` tells subscribers to re-read their state.
 *
 * Nothing runs at import time. While connected the only timer is the local liveness check (two
 * missed heartbeats close the socket); while idle there is no timer and no request.
 */
import { abortableDelay, type BackoffDelay, boundedBackoffMs } from './bounded-backoff';
import {
  parsePollReply,
  parseServerMessage,
  REALTIME_PROTOCOL,
  type RealtimeChangeRing,
  type RealtimeChannelName,
  RealtimeCursor,
  type RealtimeLatestEvent,
  type RealtimeMustEvent,
  topicMatches,
} from './realtime-protocol';

/** What a subscriber receives for its topic. */
export interface RealtimeSubscriber {
  /** A must-deliver message, in sequence order, exactly once. */
  onEvent?: (event: RealtimeMustEvent) => void;
  /** The topic's newest value; stale values in between may never arrive. */
  onLatest?: (latest: RealtimeLatestEvent) => void;
  /** The cursor could not be resumed: messages may be missing, so re-read the state. */
  onReset?: () => void;
}

/** `idle`: nothing subscribed. `incompatible`: the server speaks another protocol (HS2-WY8QZX). */
export type RealtimeStatus = 'idle' | 'connecting' | 'open' | 'polling' | 'incompatible';

/** The parts of a browser WebSocket the channel uses. */
export interface RealtimeSocket {
  readonly readyState: number;
  onopen: ((event: Event) => void) | null;
  onmessage: ((event: MessageEvent) => void) | null;
  onclose: ((event: CloseEvent) => void) | null;
  onerror: ((event: Event) => void) | null;
  send(data: string): void;
  close(code?: number, reason?: string): void;
}

/** A long-poll request failure that names the protocol mismatch (HTTP 409). */
export class RealtimeIncompatibleError extends Error {}

export interface RealtimeChannelOptions {
  channel: RealtimeChannelName;
  /** Open the channel WebSocket (`/rt/{channel}/ws`, authenticated like `/ws/sync`). */
  openSocket: (channel: RealtimeChannelName) => RealtimeSocket;
  /**
   * One long poll (`GET /rt/{channel}/poll?<query>`): resolves with the parsed JSON body, rejects
   * with {@link RealtimeIncompatibleError} on a 409 protocol mismatch, and otherwise on failure.
   */
  poll: (channel: RealtimeChannelName, query: URLSearchParams, signal: AbortSignal) => Promise<unknown>;
  delay?: BackoffDelay;
  setTimer?: (callback: () => void, ms: number) => number;
  clearTimer?: (timer: number) => void;
  /** Consecutive failed socket opens before the channel uses the long poll. */
  socketFailuresBeforePoll?: number;
  pollWaitMs?: number;
  /** The client build a web host's bridge names on `welcome` (HS2-KPJWBK, HS2-00JF6R). */
  onClientBuild?: (build: string) => void;
}

/** A connection that ended or failed without a reason of its own (a socket close or refusal). */
export const REALTIME_CONNECTION_LOST = 'The real-time channel connection was lost.';

const SOCKET_OPEN = 1;
const DEFAULT_SOCKET_FAILURES_BEFORE_POLL = 2;
const DEFAULT_POLL_WAIT_MS = 25_000;
const RECOVERY_WELCOME_TIMEOUT_MS = 10_000;
type RealtimeTransport = 'socket' | 'poll';
/** Reads `aborted` afresh: an abort can land during any `await`, which narrowing cannot see. */
const isAborted = (signal: AbortSignal) => signal.aborted;

/** Extra time past two heartbeats before a quiet socket counts as dead. */
const LIVENESS_GRACE_MS = 5_000;

export class RealtimeChannel {
  readonly cursor = new RealtimeCursor();
  private readonly subscribers = new Map<string, Set<RealtimeSubscriber>>();
  private readonly statusListeners = new Set<(status: RealtimeStatus) => void>();
  private readonly availabilityListeners = new Set<() => void>();
  private readonly failureListeners = new Set<(reason: unknown) => void>();
  /** The current connection's own failure, such as the long poll's HTTP error (HS2-00JF6R). */
  private failure: unknown;
  /** Ends the current reconnect backoff early (HS2-00JF6R). */
  private nap: AbortController | undefined;
  private availableTopics: ReadonlySet<string> | undefined;
  private scopedCheckout: string | undefined;
  /** HS2-X5ARXN: the latest handshake's change-ring position and the topics that handshake covered. */
  private ring: { position: RealtimeChangeRing; topics: readonly string[] } | undefined;
  private currentStatus: RealtimeStatus = 'idle';
  private socket: RealtimeSocket | undefined;
  private run: AbortController | undefined;
  private pollWake: AbortController | undefined;
  private liveness: number | undefined;
  /** Ends the current socket session as if it closed (the liveness check). */
  private endSocket: (() => void) | undefined;
  private heartbeatMs = 0;
  private incompatible: { transport: RealtimeTransport; retryWhenDemanded: boolean } | undefined;
  private readonly delay: BackoffDelay;
  private readonly setTimer: (callback: () => void, ms: number) => number;
  private readonly clearTimer: (timer: number) => void;

  constructor(private readonly options: RealtimeChannelOptions) {
    this.delay = options.delay ?? abortableDelay;
    this.setTimer = options.setTimer ?? ((callback, ms) => window.setTimeout(callback, ms));
    this.clearTimer =
      options.clearTimer ??
      ((timer) => {
        window.clearTimeout(timer);
      });
  }

  get status(): RealtimeStatus {
    return this.currentStatus;
  }

  onStatus(listener: (status: RealtimeStatus) => void): () => void {
    this.statusListeners.add(listener);
    return () => this.statusListeners.delete(listener);
  }

  /**
   * Every connection that ends or fails while topics are followed: a socket that closed, was refused
   * or went quiet, or a long poll that failed (HS2-00JF6R). The poll's own error is passed on, so a
   * caller can recognise a lost project session; a socket gives {@link REALTIME_CONNECTION_LOST}. A
   * protocol mismatch is reported by the `incompatible` status instead, and stopping reports nothing.
   */
  onFailure(listener: (reason: unknown) => void): () => void {
    this.failureListeners.add(listener);
    return () => this.failureListeners.delete(listener);
  }

  /**
   * Retry now if the channel is waiting out a reconnect backoff, and start the backoff over
   * (HS2-ZTAJ1R, HS2-00JF6R). A connected, idle or incompatible channel ignores it, so a wake never
   * adds a request of its own.
   */
  wake(): void {
    this.nap?.abort();
  }

  /** The latest handshake's explicit topic support, or undefined before negotiation. */
  topicAvailable(topic: string): boolean | undefined {
    return this.availableTopics?.has(topic);
  }

  /**
   * The checkout the latest `welcome` or poll reply names for a `scope=checkout` tickets connection
   * (HS2-BR4TFX), or undefined for an unscoped one or before negotiation (HS2-44YMZ1).
   */
  get checkoutScope(): string | undefined {
    return this.scopedCheckout;
  }

  /**
   * The change-ring position the latest `welcome` or poll reply was served at (HS2-X5ARXN), when that
   * handshake already covered `topic`. Every change recorded up to it was published at or below the
   * handshake's sequence, so the channel delivers every later change for the topic. A topic subscribed
   * after the handshake gets undefined: the server sends a subscription only what is published after it.
   */
  changeRing(topic: string): RealtimeChangeRing | undefined {
    const ring = this.ring;
    return ring?.topics.some((pattern) => topicMatches(pattern, topic)) ? ring.position : undefined;
  }

  onAvailableTopics(listener: () => void): () => void {
    this.availabilityListeners.add(listener);
    return () => this.availabilityListeners.delete(listener);
  }

  private setAvailableTopics(topics?: readonly string[]): void {
    if (topics === undefined) {
      if (this.availableTopics === undefined) return;
      this.availableTopics = undefined;
    } else {
      const next = new Set(topics);
      if (this.availableTopics?.size === next.size && [...next].every((topic) => this.availableTopics?.has(topic)))
        return;
      this.availableTopics = next;
    }
    for (const listener of [...this.availabilityListeners]) listener();
  }

  /** The topics with at least one subscriber. */
  get topics(): string[] {
    return [...this.subscribers.keys()];
  }

  /** Follow `topic` until the returned function is called. */
  subscribe(topic: string, subscriber: RealtimeSubscriber): () => void {
    let set = this.subscribers.get(topic);
    const added = !set;
    if (!set) this.subscribers.set(topic, (set = new Set()));
    set.add(subscriber);
    if (added) this.topicsChanged({ subscribe: [topic] });
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      const current = this.subscribers.get(topic);
      current?.delete(subscriber);
      if (current?.size === 0) {
        this.subscribers.delete(topic);
        this.cursor.forget(topic, this.topics);
        this.topicsChanged({ unsubscribe: [topic] });
      }
    };
  }

  /** Stop everything; later subscribes start again. */
  close(): void {
    this.incompatible = undefined;
    this.stop('idle');
  }

  /** Retry a mismatch once, when the project's existing authenticated stream reconnects (HS2-WY8QZX). */
  retryIncompatible(): void {
    if (!this.incompatible || this.run) return;
    this.incompatible.retryWhenDemanded = true;
    this.startAuthorizedRecovery();
  }

  private startAuthorizedRecovery(): void {
    if (!this.incompatible?.retryWhenDemanded || !this.subscribers.size) return;
    this.incompatible.retryWhenDemanded = false;
    this.start(this.incompatible.transport);
  }

  private topicsChanged(change: { subscribe?: string[]; unsubscribe?: string[] }): void {
    if (!this.subscribers.size) {
      // Keep an interrupted probe available for renewed demand, without running it in the background.
      if (this.incompatible && this.run) this.incompatible.retryWhenDemanded = true;
      this.stop(this.incompatible ? 'incompatible' : 'idle');
      return;
    }
    if (this.currentStatus === 'incompatible') {
      this.startAuthorizedRecovery();
      return;
    }
    if (!this.run) {
      this.start();
      return;
    }
    if (this.socket?.readyState === SOCKET_OPEN && this.currentStatus === 'open') {
      if (change.subscribe) this.socket.send(JSON.stringify({ type: 'subscribe', topics: change.subscribe }));
      if (change.unsubscribe) this.socket.send(JSON.stringify({ type: 'unsubscribe', topics: change.unsubscribe }));
    }
    // A waiting long poll is reissued with the new topics.
    this.pollWake?.abort();
  }

  private setStatus(status: RealtimeStatus): void {
    if (status === this.currentStatus) return;
    this.currentStatus = status;
    for (const listener of [...this.statusListeners]) listener(status);
  }

  private stop(status: RealtimeStatus): void {
    this.run?.abort();
    this.run = undefined;
    this.pollWake?.abort();
    this.pollWake = undefined;
    this.dropSocket();
    this.ring = undefined;
    this.setAvailableTopics(status === 'incompatible' ? [] : undefined);
    this.setStatus(status);
  }

  private dropSocket(): void {
    if (this.liveness !== undefined) this.clearTimer(this.liveness);
    this.liveness = undefined;
    this.endSocket = undefined;
    const socket = this.socket;
    this.socket = undefined;
    if (!socket) return;
    socket.onopen = socket.onmessage = socket.onclose = socket.onerror = null;
    socket.close();
  }

  private start(recovery?: RealtimeTransport): void {
    const run = new AbortController();
    this.run = run;
    void this.loop(run.signal, recovery);
  }

  private async loop(signal: AbortSignal, recovery?: RealtimeTransport): Promise<void> {
    const limit = this.options.socketFailuresBeforePoll ?? DEFAULT_SOCKET_FAILURES_BEFORE_POLL;
    let failures = 0,
      openFailures = recovery === 'poll' ? limit : 0;
    while (!signal.aborted) {
      this.setStatus('connecting');
      const usePoll = openFailures >= limit;
      const outcome = usePoll
        ? await this.pollSession(signal, recovery !== undefined)
        : await this.socketSession(signal, recovery !== undefined);
      if (isAborted(signal)) return;
      if (outcome === 'incompatible' || (recovery !== undefined && outcome !== 'opened')) {
        this.incompatible = { transport: usePoll ? 'poll' : 'socket', retryWhenDemanded: false };
        this.stop('incompatible');
        return;
      }
      recovery = undefined;
      if (usePoll && outcome === 'failed') this.setAvailableTopics([]);
      if (outcome === 'opened') {
        failures = 0;
        openFailures = 0;
      } else {
        failures += 1;
        if (outcome === 'unopened') openFailures += 1;
      }
      // Reconnect after a bounded backoff; a session that was open retries after the first step.
      this.setStatus('connecting');
      const reason = this.failure ?? new Error(REALTIME_CONNECTION_LOST);
      this.failure = undefined;
      for (const listener of [...this.failureListeners]) listener(reason);
      if (isAborted(signal)) return;
      if (await this.backoff(boundedBackoffMs(Math.max(failures, 1)), signal)) failures = 0;
    }
  }

  /** Wait out one backoff step; true when {@link wake} ended it early. */
  private async backoff(ms: number, signal: AbortSignal): Promise<boolean> {
    const nap = new AbortController();
    const stop = () => {
      nap.abort();
    };
    signal.addEventListener('abort', stop, { once: true });
    this.nap = nap;
    try {
      await this.delay(ms, nap.signal);
    } finally {
      signal.removeEventListener('abort', stop);
      if (this.nap === nap) this.nap = undefined;
    }
    return nap.signal.aborted && !isAborted(signal);
  }

  /** One socket from open to close: `opened` if it got its welcome, `unopened` if it never opened. */
  private socketSession(
    signal: AbortSignal,
    recovering: boolean,
  ): Promise<'opened' | 'unopened' | 'failed' | 'incompatible'> {
    return new Promise((resolve) => {
      let socket: RealtimeSocket;
      try {
        socket = this.options.openSocket(this.options.channel);
      } catch {
        resolve('unopened');
        return;
      }
      this.socket = socket;
      let opened = false,
        welcomed = false;
      // HS2-4CTS4B: the topics `hello` listed. A topic subscribed or dropped after `hello` and
      // before `welcome` is not sent then (the session is not open yet); it is sent on `welcome`.
      let helloTopics: readonly string[] = [];
      let recoveryTimer: number | undefined;
      const clearRecoveryTimer = () => {
        if (recoveryTimer !== undefined) this.clearTimer(recoveryTimer);
        recoveryTimer = undefined;
      };
      const finish = (outcome: 'opened' | 'unopened' | 'failed' | 'incompatible') => {
        clearRecoveryTimer();
        signal.removeEventListener('abort', aborted);
        if (this.socket === socket) this.dropSocket();
        resolve(outcome);
      };
      const aborted = () => {
        finish('failed');
      };
      signal.addEventListener('abort', aborted, { once: true });
      if (recovering)
        recoveryTimer = this.setTimer(() => {
          finish('failed');
        }, RECOVERY_WELCOME_TIMEOUT_MS);
      this.endSocket = () => {
        finish(welcomed ? 'opened' : 'failed');
      };
      socket.onopen = () => {
        opened = true;
        helloTopics = this.topics;
        socket.send(this.cursor.hello(helloTopics));
      };
      socket.onerror = () => undefined;
      socket.onclose = () => {
        finish(welcomed ? 'opened' : opened ? 'failed' : 'unopened');
      };
      socket.onmessage = (event) => {
        const message = typeof event.data === 'string' ? parseServerMessage(event.data) : undefined;
        if (!message) return;
        this.armLiveness(socket);
        switch (message.type) {
          case 'welcome':
            if (message.protocol !== REALTIME_PROTOCOL) {
              finish('incompatible');
              break;
            }
            clearRecoveryTimer();
            this.incompatible = undefined;
            welcomed = true;
            this.heartbeatMs = message.heartbeat_ms;
            this.armLiveness(socket);
            this.cursor.welcome(message.epoch, message.seq);
            this.scopedCheckout = message.checkout_scope;
            this.ring = message.change_ring && { position: message.change_ring, topics: helloTopics };
            if (message.client_build !== undefined) this.options.onClientBuild?.(message.client_build);
            this.setAvailableTopics(message.available_topics ?? []);
            this.setStatus('open');
            this.sendTopicsChangedSinceHello(socket, helloTopics);
            break;
          case 'reset':
            this.reset(message.epoch, message.seq);
            break;
          case 'event':
            this.deliverEvent(message);
            break;
          case 'latest':
            this.deliverLatest(message);
            break;
          case 'heartbeat':
            this.cursor.advance(message.seq);
            break;
          case 'incompatible':
            finish('incompatible');
            break;
          case 'error':
            break;
        }
      };
    });
  }

  /** HS2-4CTS4B: send the subscription changes made between `hello` and `welcome`. */
  private sendTopicsChangedSinceHello(socket: RealtimeSocket, helloTopics: readonly string[]): void {
    // HS2-44YMZ1: a status listener may have dropped the last topic, which closes this socket.
    if (this.socket !== socket || socket.readyState !== SOCKET_OPEN) return;
    const listed = new Set(helloTopics),
      added = this.topics.filter((topic) => !listed.has(topic)),
      removed = helloTopics.filter((topic) => !this.subscribers.has(topic));
    if (added.length) socket.send(JSON.stringify({ type: 'subscribe', topics: added }));
    if (removed.length) socket.send(JSON.stringify({ type: 'unsubscribe', topics: removed }));
  }

  private armLiveness(socket: RealtimeSocket): void {
    if (!this.heartbeatMs || this.socket !== socket) return;
    if (this.liveness !== undefined) this.clearTimer(this.liveness);
    // Two missed heartbeats: the connection is dead even if the browser has not noticed.
    this.liveness = this.setTimer(
      () => {
        if (this.socket === socket) this.endSocket?.();
      },
      this.heartbeatMs * 2 + LIVENESS_GRACE_MS,
    );
  }

  /**
   * Long polls until one fails: `opened` after any successful reply. A session that resumes a cursor
   * (after a dropped socket or a failed poll) asks its first poll not to wait (HS2-XJ0KD6): a held
   * poll would hide that the server is back for up to its whole `wait_ms`, so the project's stream
   * lifecycle (§40.18) would report the reconnect late. One zero-wait request per new session; an
   * answered session long polls as before.
   */
  private async pollSession(signal: AbortSignal, recovering: boolean): Promise<'opened' | 'failed' | 'incompatible'> {
    let answered = false;
    const prompt = recovering || this.cursor.epoch !== undefined;
    while (!signal.aborted) {
      const wake = new AbortController();
      this.pollWake = wake;
      const abortWake = () => {
        wake.abort();
      };
      signal.addEventListener('abort', abortWake, { once: true });
      try {
        const wait = prompt && !answered ? 0 : (this.options.pollWaitMs ?? DEFAULT_POLL_WAIT_MS);
        const topics = this.topics;
        const query = this.cursor.pollQuery(topics, wait);
        const payload = await this.options.poll(this.options.channel, query, wake.signal);
        if (isAborted(wake.signal)) continue;
        const reply = parsePollReply(payload);
        if (!reply) {
          this.failure = new Error('The real-time channel sent a reply this client cannot read.');
          return 'failed';
        }
        if (reply.protocol !== REALTIME_PROTOCOL) return 'incompatible';
        this.incompatible = undefined;
        answered = true;
        this.scopedCheckout = reply.checkout_scope;
        this.ring = reply.change_ring && { position: reply.change_ring, topics };
        this.setAvailableTopics(reply.available_topics ?? []);
        this.setStatus('polling');
        if (reply.reset) this.reset(reply.epoch, reply.seq);
        else this.cursor.welcome(reply.epoch, reply.seq);
        for (const event of reply.events) this.deliverEvent(event);
        for (const latest of reply.latest) this.deliverLatest(latest);
        this.cursor.advance(reply.seq);
      } catch (reason) {
        // A topic change aborts this wait; the loop starts a new poll only if the channel still owns demand.
        if (isAborted(wake.signal)) continue;
        if (reason instanceof RealtimeIncompatibleError) return 'incompatible';
        this.failure = reason;
        return answered ? 'opened' : 'failed';
      } finally {
        signal.removeEventListener('abort', abortWake);
        if (this.pollWake === wake) this.pollWake = undefined;
      }
    }
    return answered ? 'opened' : 'failed';
  }

  private reset(epoch: string, seq: number): void {
    this.cursor.reset(epoch, seq);
    for (const set of [...this.subscribers.values()]) for (const subscriber of [...set]) subscriber.onReset?.();
  }

  /** Every subscriber whose topic or `prefix*` pattern covers `topic`. */
  private matching(topic: string): RealtimeSubscriber[] {
    return [...this.subscribers].flatMap(([pattern, set]) => (topicMatches(pattern, topic) ? [...set] : []));
  }

  private deliverEvent(event: RealtimeMustEvent): void {
    if (!this.cursor.acceptEvent(event.seq)) return;
    for (const subscriber of this.matching(event.topic)) subscriber.onEvent?.(event);
  }

  private deliverLatest(latest: RealtimeLatestEvent): void {
    const subscribers = this.matching(latest.topic);
    if (!subscribers.length || !this.cursor.acceptLatest(latest.topic, latest.version)) return;
    for (const subscriber of subscribers) subscriber.onLatest?.(latest);
  }
}
