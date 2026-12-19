/**
 * HS2-00JF6R (docs/40 §40.18): a project's stream lifecycle from its checkout-scoped `tickets`
 * channel. The legacy change stream (`/ws/sync`, `/ws/poll`) reports when it (re)establishes
 * continuity and when it fails; the project's resync re-reads, stream health, session recheck,
 * session-lost reopen and the source-qualified reconnect signal (HS2-WY8QZX) all hang off those two
 * reports. This module derives the same two reports from the channel, so the project keeps them
 * once the legacy stream is retired (HS2-AD0BXV).
 *
 * Only a connection the bridge bound to the project's checkout counts: an unscoped one (an older
 * bridge or server, a direct connection) is not the project's stream, and the tickets follower lets
 * it go (`tickets-channel-changes.ts`). Nothing here opens a connection, sends a frame or starts a
 * timer; the channel's own backoff paces its retries.
 */
import { type RealtimeChannel, RealtimeIncompatibleError } from './realtime-channel';

/** Why the project's channel (re)established continuity, as the legacy stream names it. */
export type ProjectChannelResync = 'initial' | 'reconnect';

export interface ProjectChannelLifecycleHandlers {
  /** The channel reached the project's scope: `initial` the first time, `reconnect` after a failure. */
  resync(reason: ProjectChannelResync): void;
  /** A connection failed or dropped, or the server speaks another protocol. */
  failed(reason: unknown): void;
}

/** The failure reported when the server answers with another protocol version (HS2-WY8QZX). */
export const CHANNEL_PROTOCOL_MISMATCH = 'The server speaks another real-time protocol version.';

export function followProjectChannelLifecycle(channel: RealtimeChannel, handlers: ProjectChannelLifecycleHandlers) {
  const scoped = () => channel.checkoutScope !== undefined;
  let established = false,
    down = false;
  const unwatch = channel.onStatus((status) => {
    if (status === 'open' || status === 'polling') {
      if (!scoped()) return;
      if (!established) {
        established = true;
        down = false;
        handlers.resync('initial');
      } else if (down) {
        down = false;
        handlers.resync('reconnect');
      }
    } else if (status === 'incompatible' && !down) {
      down = true;
      handlers.failed(new RealtimeIncompatibleError(CHANNEL_PROTOCOL_MISMATCH));
    }
  });
  const unfail = channel.onFailure((reason) => {
    down = true;
    handlers.failed(reason);
  });
  const live = () => scoped() && (channel.status === 'open' || channel.status === 'polling');
  // The project's channel may already be open for another surface (orchestration, workers).
  if (live()) {
    established = true;
    handlers.resync('initial');
  }
  return {
    /** Whether the channel currently serves the project's checkout scope. */
    live,
    stop() {
      unwatch();
      unfail();
    },
  };
}
