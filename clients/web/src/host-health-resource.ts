import { signal } from 'kerfjs';

import type { ChangeEvent } from './api';
import { type HostHealthSnapshot, parseHostHealthSnapshot } from './host-health';
import type { ProviderUsageSnapshot } from './provider-allowances';
import type { RealtimeChannel } from './realtime-channel';
import { HOST_HEALTH_SNAPSHOT_TOPIC } from './realtime-protocol';

export interface ChangeReadState<T> {
  snapshot?: T;
  loading: boolean;
  error?: string;
}

export type HostHealthResourceState = ChangeReadState<HostHealthSnapshot>;

type Transport = { hostHealth: () => Promise<HostHealthSnapshot> };

const message = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));

export type HostHealthChannel = Pick<RealtimeChannel, 'subscribe' | 'status' | 'topicAvailable'>;

/** Visible Stats follows complete snapshots. Other consumers and old peers retain event-driven reads. */
export function createHostHealthResource(transport: () => Transport) {
  let usingHost = () => false;
  const resource = createChangeReadResource(
    () => transport().hostHealth(),
    'host_health',
    () => !usingHost(),
  );

  function followLatest(channel: HostHealthChannel): () => void {
    let receivedSnapshot = false;
    const isSupported = () =>
      (channel.status === 'open' || channel.status === 'polling') &&
      channel.topicAvailable(HOST_HEALTH_SNAPSHOT_TOPIC) === true;
    const hasSnapshot = () => receivedSnapshot && isSupported();
    usingHost = hasSnapshot;
    const unsubscribe = channel.subscribe(HOST_HEALTH_SNAPSHOT_TOPIC, {
      onLatest: ({ data }) => {
        if (usingHost !== hasSnapshot || !isSupported()) return;
        try {
          const snapshot = parseHostHealthSnapshot(data);
          receivedSnapshot = true;
          resource.acceptSnapshot(snapshot);
        } catch {
          receivedSnapshot = false;
          void resource.refresh();
        }
      },
      onReset: () => {
        receivedSnapshot = false;
      },
    });
    return () => {
      if (usingHost === hasSnapshot) usingHost = () => false;
      unsubscribe();
    };
  }

  return { ...resource, followLatest };
}

export type HostHealthResource = ReturnType<typeof createHostHealthResource>;

/**
 * The host's AI provider allowances (HS2-DWH09K), read the same way: once, then for each
 * `provider_usage` event and on resync, never on a timer.
 */
export function createProviderUsageResource(
  transport: () => {
    hostProviderUsage: () => Promise<ProviderUsageSnapshot>;
  },
) {
  return createChangeReadResource(() => transport().hostProviderUsage(), 'provider_usage');
}

export type ProviderUsageResource = ReturnType<typeof createProviderUsageResource>;

/** One server snapshot that a change-event kind invalidates; the shared read, coalescing, and resync. */
export function createChangeReadResource<T>(load: () => Promise<T>, kind: string, readInvalidations = () => true) {
  const state = signal<ChangeReadState<T>>({ loading: false });
  let reading: Promise<void> | undefined;
  let pending: 'explicit' | 'invalidation' | undefined;
  let snapshotVersion = 0;
  let disposed = false;
  /** The newest event cursor already acted on; reset on resync because a restarted server restarts its cursors. */
  let seen: number | undefined;

  const repeat = () => !disposed && (pending === 'explicit' || (pending === 'invalidation' && readInvalidations()));

  async function read(): Promise<void> {
    for (;;) {
      pending = undefined;
      const version = snapshotVersion;
      state.value = { ...state.peek(), loading: true };
      try {
        const snapshot = await load();
        if (!disposed && version === snapshotVersion) state.value = { snapshot, loading: false };
      } catch (reason) {
        // Keep the last snapshot visible; the error says it may be stale.
        if (!disposed && version === snapshotVersion)
          state.value = { snapshot: state.peek().snapshot, loading: false, error: message(reason) };
      }
      if (!repeat()) return;
    }
  }

  /** Read the snapshot now, or once more after the read already in flight. */
  function readOrQueue(reason: 'explicit' | 'invalidation'): Promise<void> {
    if (disposed || (reason === 'invalidation' && !readInvalidations())) return Promise.resolve();
    if (reading) {
      pending = pending === 'explicit' ? pending : reason;
      return reading;
    }
    reading = read().finally(() => {
      reading = undefined;
    });
    return reading;
  }

  function refresh(): Promise<void> {
    return readOrQueue('explicit');
  }

  /** A newer pushed state takes precedence over an earlier in-flight HTTP read. */
  function acceptSnapshot(snapshot: T) {
    if (disposed) return;
    snapshotVersion += 1;
    state.value = { snapshot, loading: false };
  }

  /** Feed change events from any stream of this server; only new events of `kind` trigger a read. */
  function applyEvents(events: readonly ChangeEvent[]): Promise<void> | undefined {
    let fresh = false;
    for (const event of events) {
      if (event.kind !== kind) continue;
      if (event.cursor === undefined || seen === undefined || event.cursor > seen) fresh = true;
      if (event.cursor !== undefined) seen = Math.max(seen ?? event.cursor, event.cursor);
    }
    return fresh ? readOrQueue('invalidation') : undefined;
  }

  /** The change stream (re)started or overflowed: events may have been missed. */
  function resync(): Promise<void> {
    seen = undefined;
    return readOrQueue('invalidation');
  }

  function dispose() {
    disposed = true;
  }

  return { state, refresh, applyEvents, resync, dispose, acceptSnapshot };
}
