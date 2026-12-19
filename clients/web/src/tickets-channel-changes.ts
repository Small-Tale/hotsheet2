/**
 * HS2-44YMZ1 (docs/40 §40.15, §40.16): a project's ticket change kinds arrive on its `tickets`
 * channel, bound by the bridge to the project's checkout scope. The legacy change stream
 * (`/ws/sync`, `/ws/poll`) still delivers the same events until it is retired, so the two
 * transports share one ledger of change-ring positions: whichever delivers an event first applies
 * it, and the other copy is dropped. There is no switch-over moment, so an event published before
 * the channel's `welcome` is still applied once, by the legacy stream.
 *
 * Ticket kinds are re-read nudges (§40.8): the server writes its state before it publishes, so a
 * copy the ledger has forgotten costs only one more read, never a wrong state.
 */
import type { ChangeEvent, PollResponse } from './api';
import { isHostLatestKind } from './host-channel-changes';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import type { RealtimeChangeRing, RealtimePollReply } from './realtime-protocol';

/** Every store's must-deliver change events; a scoped connection narrows it to the checkout's. */
export const TICKETS_STORE_EVENTS_TOPIC = 'store:*';

/** Kinds the server mirrors onto the `host` channel instead (`realtime/mirror.rs`, docs/40 §40.8). */
const HOST_KINDS = new Set([
  'activity',
  'announce',
  'browser_grants',
  'drive_provider_usage',
  'feature_settings',
  'host_health',
  'live_state',
  'mcp_presence',
  'notification',
  'notification_acknowledged',
  'pairing_requests',
  'permission_asked',
  'permission_resolved',
  'permission_rules_changed',
  'provider_usage',
  'standby_settings',
  'terminal_provider_usage',
  'tool_capacity',
  'turn_event',
]);

/**
 * Whether the server mirrors `kind` onto the `tickets` channel: every kind that is not a host or
 * terminal kind, including kinds this client does not know yet. `withheld` exists only on the
 * legacy stream, where it marks an event a remote caller may not see.
 */
export function isTicketsChannelKind(kind: string): boolean {
  return kind !== 'withheld' && !HOST_KINDS.has(kind) && !kind.startsWith('terminal_');
}

/** Bounded memory of the change-ring positions one project has applied, by server run and cursor. */
export function createChangeCursorLedger(limit = 4096) {
  const seen = new Set<string>();
  return {
    /** True the first time this position is offered, by either transport. */
    claim(epoch: string, cursor: number): boolean {
      const key = `${epoch}\n${cursor}`;
      if (seen.has(key)) return false;
      seen.add(key);
      if (seen.size > limit) {
        const [oldest] = seen;
        if (oldest !== undefined) seen.delete(oldest);
      }
      return true;
    },
  };
}

export type ChangeCursorLedger = ReturnType<typeof createChangeCursorLedger>;

/**
 * Whether a channel also delivers `kind` to the project, so both transports share its ledger: the
 * tickets kinds, the host latest-value kinds (HS2-C47C43) and `terminal_renamed` on Terminal
 * control's terminal channel (HS2-C47C43).
 */
export function isLedgerKind(kind: string): boolean {
  return isTicketsChannelKind(kind) || isHostLatestKind(kind) || kind === 'terminal_renamed';
}

/**
 * The legacy stream's half of the ledger: its events that a channel already delivered are dropped.
 * Events without a ring position (an older server) pass unchanged.
 */
export function legacyChannelFilter(ledger: ChangeCursorLedger) {
  return (response: PollResponse): PollResponse => {
    if (response.overflow || response.epoch === undefined) return response;
    const { epoch } = response;
    const events = response.events.filter(
      (event) => !isLedgerKind(event.kind) || event.cursor === undefined || ledger.claim(epoch, event.cursor),
    );
    return events.length === response.events.length ? response : { ...response, events };
  };
}

/** A mirrored tickets-kind change event with its ring position, or undefined. */
export function parseTicketsChannelEvent(data: unknown): (ChangeEvent & { cursor: number; epoch: string }) | undefined {
  if (
    !isRecord(data) ||
    typeof data.kind !== 'string' ||
    !isTicketsChannelKind(data.kind) ||
    typeof data.store !== 'string' ||
    typeof data.id !== 'string' ||
    typeof data.slug !== 'string' ||
    typeof data.epoch !== 'string' ||
    typeof data.cursor !== 'number' ||
    !Number.isSafeInteger(data.cursor) ||
    data.cursor <= 0
  )
    return undefined;
  return data as unknown as ChangeEvent & { cursor: number; epoch: string };
}

/**
 * HS2-X5ARXN (docs/40 §40.19): a scoped tickets channel's ring replay as the change page the
 * handshake-gap check reconciles. `ring` is the watermark the replay was asked below. A reply that
 * could not replay the span (`reset`), or one the bridge did not scope, is an overflow, so the
 * project reads its tickets again rather than risk a lost change.
 */
export function ringReplayPage(reply: RealtimePollReply, ring: RealtimeChangeRing): PollResponse {
  if (reply.reset || reply.checkout_scope === undefined)
    return { cursor: ring.cursor, epoch: ring.epoch, events: [], overflow: true };
  const events = reply.events.flatMap(({ data }) => {
    const event = parseTicketsChannelEvent(data);
    return event?.epoch === ring.epoch ? [event] : [];
  });
  return { cursor: ring.cursor, epoch: ring.epoch, events, overflow: false };
}

export interface TicketsChannelChangesOptions {
  /** Apply one event exactly as the legacy stream's consumer would. */
  deliver(response: PollResponse): void;
  /** The channel could not resume its cursor: reconcile as after a legacy overflow. */
  reset(): void;
}

/**
 * Follow the project's checkout-scoped ticket changes. A connection the bridge did not scope (an
 * older bridge or server, a direct connection) would carry every store's events, so the follower
 * applies nothing from it and lets go of the topic; the legacy stream keeps delivering.
 */
export function followTicketsChannel(
  channel: RealtimeChannel,
  ledger: ChangeCursorLedger,
  options: TicketsChannelChangesOptions,
) {
  const scoped = () => channel.checkoutScope !== undefined;
  let unfollow: (() => void) | undefined;
  const release = () => {
    unwatch();
    unfollow?.();
    unfollow = undefined;
  };
  const unwatch = channel.onStatus((status) => {
    if ((status === 'open' || status === 'polling') && !scoped()) release();
  });
  unfollow = channel.subscribe(TICKETS_STORE_EVENTS_TOPIC, {
    onEvent({ data }) {
      if (!scoped()) return;
      const event = parseTicketsChannelEvent(data);
      if (!event || !ledger.claim(event.epoch, event.cursor)) return;
      options.deliver({ cursor: event.cursor, epoch: event.epoch, events: [event], overflow: false });
    },
    onReset() {
      if (scoped()) options.reset();
    },
  });
  return {
    /** Whether the channel is connected in the checkout scope and delivering this project's changes. */
    active: () => unfollow !== undefined && scoped() && (channel.status === 'open' || channel.status === 'polling'),
    stop: release,
  };
}
