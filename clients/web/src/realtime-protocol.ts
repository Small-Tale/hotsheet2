/**
 * The shared real-time channel protocol (HS2-78H260, docs/40-realtime-channels.md): message shapes,
 * their validators, and the client's resume state. Pure; `realtime-channel.ts` runs the transport.
 *
 * Must-deliver messages carry a channel sequence number and are resent from the client's cursor
 * after a reconnect. Latest-value messages carry a per-topic version; the server sends only the
 * newest, and every (re)subscribe gets the current value. A `reset` means the cursor could not be
 * resumed and the client re-reads its state.
 */

import { type ResponseParser, ServerResponseShapeError } from './server-response-parsers';

/** Must match `REALTIME_PROTOCOL` in `crates/hotsheet-server/src/realtime/mod.rs`. */
export const REALTIME_PROTOCOL = 1;
export const SYSTEMS_CAPACITY_TOPIC = 'systems_capacity';
export const HOST_NOTIFICATIONS_TOPIC = 'notifications';
export const HOST_PERMISSIONS_TOPIC = 'permissions';
/** HS2-5Z8HY5: every permission event with its identity, for a verified checkout's host channel. */
export const HOST_MACHINE_PERMISSIONS_TOPIC = 'machine_permissions';
/** HS2-5Z8HY5: every store's ordered host events (`turn_event`, `activity`) on the host channel. */
export const HOST_STORE_EVENTS_TOPIC = 'store:*';
export const HOST_HEALTH_SNAPSHOT_TOPIC = 'host_health_snapshot';
/** HS2-PYP3P1: the bridged checkout's own orchestration target lines on the `tickets` channel. */
export const ORCHESTRATION_TARGET_LINES_TOPIC = 'orchestration_target_lines';
/** HS2-PYP3P1: the advertised family of a remote checkout's target lines on this machine's `tickets` channel. */
export const ORCHESTRATION_REMOTE_TARGET_LINES_TOPIC = 'orchestration_remote_target_lines';

/** The topic of the lines this machine plans for `checkout` on the remote server registered as `registration`. */
export function orchestrationRemoteTargetLinesTopic(registration: string, checkout: string): string {
  return `${ORCHESTRATION_REMOTE_TARGET_LINES_TOPIC}:${registration}:${checkout}`;
}

/** Whether a `tickets` topic follows the bridged checkout's target lines (HS2-PYP3P1). */
export function isOrchestrationTargetLinesTopic(topic: string): boolean {
  return topic === ORCHESTRATION_TARGET_LINES_TOPIC || topic.startsWith(`${ORCHESTRATION_REMOTE_TARGET_LINES_TOPIC}:`);
}
/** HS2-MA5VQA: the checkout-bound orchestration timeline on the `tickets` channel. */
export const ORCHESTRATION_TIMELINE_TOPIC = 'orchestration_timeline';
/** HS2-MV2YGD: the checkout-bound orchestration run events on the `tickets` channel. */
export const ORCHESTRATION_RUN_EVENTS_TOPIC = 'orchestration_run_events';
/** HS2-RK9DY5: the advertised family of the checkout's per-source worker views on the `tickets` channel. */
export const CHECKOUT_WORKERS_TOPIC = 'checkout_workers';

/** The topic of one linked Git source's worker view; `includePast` also lists past workers (HS2-CPBSG9). */
export function checkoutWorkersTopic(connectionId: string, includePast = false): string {
  return `${includePast ? 'checkout_workers_past' : CHECKOUT_WORKERS_TOPIC}:${connectionId}`;
}

/** Whether a `tickets` topic follows one of the bridged checkout's worker views (HS2-RK9DY5). */
export function isCheckoutWorkersTopic(topic: string): boolean {
  return /^checkout_workers(?:_past)?:[A-Za-z0-9._-]+$/.test(topic);
}

export type RealtimeChannelName = 'tickets' | 'host' | 'terminal';

export interface RealtimeMustEvent {
  seq: number;
  topic: string;
  data: unknown;
}

export interface RealtimeLatestEvent {
  topic: string;
  version: number;
  data: unknown;
}

/**
 * A position in the server's change ring: its run (`epoch`) and the last recorded event's cursor. A
 * checkout-scoped tickets connection's `welcome` and poll replies name the position they were served
 * at (HS2-X5ARXN, docs/40 §40.19).
 */
export interface RealtimeChangeRing {
  epoch: string;
  cursor: number;
}

export type RealtimeServerMessage =
  | {
      type: 'welcome';
      protocol: number;
      epoch: string;
      seq: number;
      heartbeat_ms: number;
      available_topics?: string[];
      /** The checkout a `scope=checkout` tickets connection serves (HS2-BR4TFX, HS2-44YMZ1). */
      checkout_scope?: string;
      /** The client build the web host serves, added by its bridge (HS2-KPJWBK, HS2-00JF6R). */
      client_build?: string;
      /** The change-ring position a checkout-scoped welcome was served at (HS2-X5ARXN). */
      change_ring?: RealtimeChangeRing;
    }
  | { type: 'reset'; epoch: string; seq: number }
  | ({ type: 'event' } & RealtimeMustEvent)
  | ({ type: 'latest' } & RealtimeLatestEvent)
  | { type: 'heartbeat'; seq: number }
  | { type: 'incompatible'; protocol: number }
  | { type: 'error'; message: string };

/** One long-poll reply (`GET /rt/{channel}/poll`). */
export interface RealtimePollReply {
  protocol: number;
  epoch: string;
  seq: number;
  reset: boolean;
  events: RealtimeMustEvent[];
  latest: RealtimeLatestEvent[];
  available_topics?: string[];
  /** The checkout a `scope=checkout` tickets connection serves (HS2-BR4TFX, HS2-44YMZ1). */
  checkout_scope?: string;
  /** The change-ring position a checkout-scoped reply was served at (HS2-X5ARXN). */
  change_ring?: RealtimeChangeRing;
}

/** Whether a subscription (`name`, or `prefix*`) covers `topic`, as the server's `Topics::matches`. */
export function topicMatches(pattern: string, topic: string): boolean {
  if (
    topic === SYSTEMS_CAPACITY_TOPIC ||
    topic === HOST_NOTIFICATIONS_TOPIC ||
    topic === HOST_PERMISSIONS_TOPIC ||
    topic === HOST_HEALTH_SNAPSHOT_TOPIC
  )
    return pattern === topic;
  return pattern.endsWith('*') ? topic.startsWith(pattern.slice(0, -1)) : pattern === topic;
}

const covered = (topics: readonly string[], topic: string) => topics.some((pattern) => topicMatches(pattern, topic));

const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const count = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;
const text = (value: unknown): value is string => typeof value === 'string';
const topicList = (value: unknown): value is string[] => Array.isArray(value) && value.every(text);

function mustEvent(value: unknown): RealtimeMustEvent | undefined {
  return record(value) && count(value.seq) && text(value.topic) && 'data' in value
    ? { seq: value.seq, topic: value.topic, data: value.data }
    : undefined;
}

/** A named change-ring position; an absent or malformed one (an older server) is simply not there. */
function changeRing(value: unknown): { change_ring: RealtimeChangeRing } | Record<string, never> {
  return record(value) && text(value.epoch) && value.epoch !== '' && count(value.cursor)
    ? { change_ring: { epoch: value.epoch, cursor: value.cursor } }
    : {};
}

function latestEvent(value: unknown): RealtimeLatestEvent | undefined {
  return record(value) && count(value.version) && text(value.topic) && 'data' in value
    ? { topic: value.topic, version: value.version, data: value.data }
    : undefined;
}

/** A server WebSocket frame, or `undefined` when it is not one this protocol defines. */
export function parseServerMessage(raw: string): RealtimeServerMessage | undefined {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (!record(value)) return undefined;
  switch (value.type) {
    case 'welcome':
      return count(value.protocol) &&
        text(value.epoch) &&
        count(value.seq) &&
        count(value.heartbeat_ms) &&
        (value.available_topics === undefined || topicList(value.available_topics)) &&
        (value.checkout_scope === undefined || text(value.checkout_scope))
        ? {
            type: 'welcome',
            protocol: value.protocol,
            epoch: value.epoch,
            seq: value.seq,
            heartbeat_ms: value.heartbeat_ms,
            ...(value.available_topics === undefined ? {} : { available_topics: value.available_topics }),
            ...(value.checkout_scope === undefined ? {} : { checkout_scope: value.checkout_scope }),
            // An absent or malformed build (an older or direct host) is not a protocol error.
            ...(text(value.client_build) ? { client_build: value.client_build } : {}),
            ...changeRing(value.change_ring),
          }
        : undefined;
    case 'reset':
      return text(value.epoch) && count(value.seq) ? { type: 'reset', epoch: value.epoch, seq: value.seq } : undefined;
    case 'event': {
      const event = mustEvent(value);
      return event && { type: 'event', ...event };
    }
    case 'latest': {
      const latest = latestEvent(value);
      return latest && { type: 'latest', ...latest };
    }
    case 'heartbeat':
      return count(value.seq) ? { type: 'heartbeat', seq: value.seq } : undefined;
    case 'incompatible':
      return count(value.protocol) ? { type: 'incompatible', protocol: value.protocol } : undefined;
    case 'error':
      return text(value.message) ? { type: 'error', message: value.message } : undefined;
    default:
      return undefined;
  }
}

/** A long-poll reply, or `undefined` when its shape is wrong. */
export function parsePollReply(value: unknown): RealtimePollReply | undefined {
  if (
    !record(value) ||
    !count(value.protocol) ||
    !text(value.epoch) ||
    !count(value.seq) ||
    typeof value.reset !== 'boolean' ||
    !Array.isArray(value.events) ||
    !Array.isArray(value.latest) ||
    (value.available_topics !== undefined && !topicList(value.available_topics)) ||
    (value.checkout_scope !== undefined && !text(value.checkout_scope))
  )
    return undefined;
  const events = value.events.map(mustEvent),
    latest = value.latest.map(latestEvent);
  if (events.some((event) => !event) || latest.some((item) => !item)) return undefined;
  return {
    protocol: value.protocol,
    epoch: value.epoch,
    seq: value.seq,
    reset: value.reset,
    events: events as RealtimeMustEvent[],
    latest: latest as RealtimeLatestEvent[],
    ...(value.available_topics === undefined ? {} : { available_topics: value.available_topics }),
    ...(value.checkout_scope === undefined ? {} : { checkout_scope: value.checkout_scope }),
    ...changeRing(value.change_ring),
  };
}

/** {@link parsePollReply} as an API response parser: a wrong shape is a server response error. */
export const parseRealtimePollReply: ResponseParser<RealtimePollReply> = (value) => {
  const reply = parsePollReply(value);
  if (!reply) throw new ServerResponseShapeError('real-time poll');
  return reply;
};

/**
 * Where a client stands in one channel: its cursor (absent before the first handshake) and the
 * latest version it holds per topic. It survives reconnects, so a new socket or poll resumes.
 */
export class RealtimeCursor {
  epoch: string | undefined;
  seq: number | undefined;
  readonly seen = new Map<string, number>();

  /**
   * A connection opened. Without a cursor the client starts at `seq`. With one, it keeps it: the
   * server follows with the resent messages (numbered up to `seq`) or, when it cannot resume
   * (another epoch, a cursor older than its ring), with a `reset`.
   */
  welcome(epoch: string, seq: number): void {
    if (this.epoch !== undefined && this.seq !== undefined) return;
    this.epoch = epoch;
    this.seq = seq;
  }

  /** Everything through `seq` was delivered (a heartbeat, or a long-poll reply). */
  advance(seq: number): void {
    if (this.seq === undefined || seq > this.seq) this.seq = seq;
  }

  /** The server could not resume; every latest value comes again. */
  reset(epoch: string, seq: number): void {
    this.epoch = epoch;
    this.seq = seq;
    this.seen.clear();
  }

  /** Whether a must-deliver message is new, recording it when it is. */
  acceptEvent(seq: number): boolean {
    if (this.seq !== undefined && seq <= this.seq) return false;
    this.seq = seq;
    return true;
  }

  /** Whether a latest value is newer than the one held, recording it when it is. */
  acceptLatest(topic: string, version: number): boolean {
    const held = this.seen.get(topic);
    if (held !== undefined && version <= held) return false;
    this.seen.set(topic, version);
    return true;
  }

  /**
   * A subscription ended; topics no remaining subscription covers get their current value again on
   * a later subscribe.
   */
  forget(pattern: string, remaining: readonly string[]): void {
    for (const topic of [...this.seen.keys()])
      if (topicMatches(pattern, topic) && !covered(remaining, topic)) this.seen.delete(topic);
  }

  /** The socket's opening message for `topics`. */
  hello(topics: readonly string[]): string {
    return JSON.stringify({
      type: 'hello',
      protocol: REALTIME_PROTOCOL,
      resume: this.epoch !== undefined && this.seq !== undefined ? { epoch: this.epoch, after: this.seq } : null,
      topics,
      seen: Object.fromEntries([...this.seen].filter(([topic]) => covered(topics, topic))),
    });
  }

  /** The long poll's query for `topics`; without a cursor it is the handshake. */
  pollQuery(topics: readonly string[], waitMs: number): URLSearchParams {
    const query = new URLSearchParams({ protocol: String(REALTIME_PROTOCOL) });
    if (this.epoch !== undefined && this.seq !== undefined) {
      query.set('epoch', this.epoch);
      query.set('after', String(this.seq));
    }
    for (const topic of topics) query.append('topic', topic);
    for (const [topic, version] of this.seen) if (covered(topics, topic)) query.append('seen', `${version}:${topic}`);
    query.set('wait_ms', String(waitMs));
    return query;
  }
}
