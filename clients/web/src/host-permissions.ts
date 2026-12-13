import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { HOST_PERMISSIONS_TOPIC } from './realtime-protocol';

export function isPermissionChange(kind: string): boolean {
  return kind === 'permission_asked' || kind === 'permission_resolved' || kind === 'permission_rules_changed';
}

interface PermissionNudge {
  kind: string;
  id: string;
  cursor?: number;
  message?: string;
}

// The two transports may overlap during upgrades and replay. Keep enough stamps to cover
// either resend ring without dropping a distinct, out-of-order invalidation.
const RECENT_PERMISSION_CURSORS = 1_024;

export function followHostPermissions(
  channel: RealtimeChannel,
  apply: (nudge: PermissionNudge) => void,
  resync: () => void,
) {
  const observed = new Set<number>();
  const available = () => channel.topicAvailable(HOST_PERMISSIONS_TOPIC) === true;
  const healthy = () => available() && (channel.status === 'open' || channel.status === 'polling');
  let supported = available();
  function accept(cursor?: number) {
    if (cursor === undefined) return true;
    if (observed.has(cursor)) return false;
    observed.add(cursor);
    if (observed.size > RECENT_PERMISSION_CURSORS) {
      const oldest = observed.values().next().value;
      if (oldest !== undefined) observed.delete(oldest);
    }
    return true;
  }

  const unwatch = channel.onStatus(() => {
    supported ||= available();
    if (healthy()) resync();
  });
  const unfollow = channel.subscribe(HOST_PERMISSIONS_TOPIC, {
    onEvent({ data }) {
      if (
        !healthy() ||
        !isRecord(data) ||
        typeof data.kind !== 'string' ||
        !isPermissionChange(data.kind) ||
        typeof data.id !== 'string' ||
        typeof data.cursor !== 'number' ||
        !Number.isSafeInteger(data.cursor) ||
        data.cursor <= 0 ||
        !accept(data.cursor)
      )
        return;
      supported = true;
      apply({
        kind: data.kind,
        id: data.id,
        cursor: data.cursor,
        ...(typeof data.message === 'string' ? { message: data.message } : {}),
      });
    },
    onReset() {
      observed.clear();
      if (healthy()) resync();
    },
  });
  if (healthy()) resync();

  return {
    isSupported: () => supported || available(),
    acceptLegacy: (nudge: PermissionNudge) => accept(nudge.cursor),
    stop() {
      unwatch();
      unfollow();
    },
  };
}
