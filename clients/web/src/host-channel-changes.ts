/**
 * HS2-C47C43 (docs/40 §40.8, §40.16): a project's host latest-value kinds arrive on its `host`
 * channel. The legacy change stream (`/ws/sync`, `/ws/poll`) still delivers the same events until it
 * is retired, so both transports share the project's ledger of change-ring positions
 * (`tickets-channel-changes.ts`): whichever delivers an event first applies it, and the other copy is
 * dropped. There is no switch-over moment, so nothing published before the channel's `welcome` is
 * lost.
 *
 * Each kind is a snapshot or a re-read nudge (§40.8): the server writes its state before it
 * publishes, so a coalesced value or a copy the ledger has forgotten costs at most one more read,
 * never a wrong state. `live_state` snapshots apply only a newer `epoch_ms` and revision.
 *
 * The page-wide host resources keep their watermark by the change ring's cursor, which both
 * transports name for one server (§40.8 rule 5). A channel `reset` re-reads them and so clears it.
 */
import type { ChangeEvent, PollResponse } from './api';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import type { ChangeCursorLedger } from './tickets-channel-changes';

/**
 * The host latest-value kinds the browser consumes (`realtime/mirror.rs` `HOST_LATEST`, docs/40
 * §40.8). `terminal_provider_usage` is mirrored too, but no browser surface reads it.
 */
export const HOST_LATEST_KINDS: ReadonlySet<string> = new Set([
  'browser_grants',
  'drive_provider_usage',
  'feature_settings',
  'host_health',
  'live_state',
  'mcp_presence',
  'pairing_requests',
  'provider_usage',
  'standby_settings',
  'tool_capacity',
]);

/** Whether the project takes `kind` from its host channel as well as the legacy stream. */
export function isHostLatestKind(kind: string): boolean {
  return HOST_LATEST_KINDS.has(kind);
}

/** Each consumed kind keeps one value per store, on the topic `<kind>:<store>`. */
export const HOST_LATEST_TOPICS: readonly string[] = [...HOST_LATEST_KINDS].map((kind) => `${kind}:*`);

/** A mirrored host latest value with its ring position, or undefined. */
export function parseHostLatestEvent(data: unknown): (ChangeEvent & { cursor: number; epoch: string }) | undefined {
  if (
    !isRecord(data) ||
    typeof data.kind !== 'string' ||
    !isHostLatestKind(data.kind) ||
    typeof data.store !== 'string' ||
    typeof data.id !== 'string' ||
    typeof data.epoch !== 'string' ||
    typeof data.cursor !== 'number' ||
    !Number.isSafeInteger(data.cursor) ||
    data.cursor <= 0
  )
    return undefined;
  return { ...data, slug: typeof data.slug === 'string' ? data.slug : '' } as unknown as ChangeEvent & {
    cursor: number;
    epoch: string;
  };
}

export interface HostLatestChangesOptions {
  /** Apply one event exactly as the legacy stream's consumer would. */
  deliver(response: PollResponse): void;
  /** The channel could not resume its cursor: re-read the host resources. */
  reset(): void;
}

/**
 * Follow the project's host latest values. The host channel is not checkout-scoped, like the legacy
 * stream, which also carries every store's host kinds; the server withholds from a remote caller the
 * kinds `/ws/sync` withholds. An older server whose values name no ring epoch delivers nothing here,
 * and the legacy stream keeps delivering.
 */
export function followHostLatestChanges(
  channel: RealtimeChannel,
  ledger: ChangeCursorLedger,
  options: HostLatestChangesOptions,
) {
  const unfollow = HOST_LATEST_TOPICS.map((topic, index) =>
    channel.subscribe(topic, {
      onLatest({ data }) {
        const event = parseHostLatestEvent(data);
        if (!event || !ledger.claim(event.epoch, event.cursor)) return;
        options.deliver({ cursor: event.cursor, epoch: event.epoch, events: [event], overflow: false });
      },
      // The channel resets every subscriber at once; one re-read covers them all.
      ...(index === 0
        ? {
            onReset: () => {
              options.reset();
            },
          }
        : {}),
    }),
  );
  return {
    stop() {
      for (const release of unfollow.splice(0)) release();
    },
  };
}
