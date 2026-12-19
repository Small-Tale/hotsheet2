import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { HOST_MACHINE_PERMISSIONS_TOPIC, HOST_PERMISSIONS_TOPIC } from './realtime-protocol';

export function isPermissionChange(kind: string): boolean {
  return kind === 'permission_asked' || kind === 'permission_resolved' || kind === 'permission_rules_changed';
}

interface PermissionNudge {
  kind: string;
  id: string;
  cursor?: number;
  message?: string;
}

/** HS2-5Z8HY5: a machine-wide nudge also names the request's permission identity. */
export interface MachinePermissionNudge extends PermissionNudge {
  store: string;
  cursor: number;
}

// The two transports may overlap during upgrades and replay. Keep enough stamps to cover
// either resend ring without dropping a distinct, out-of-order invalidation.
const RECENT_PERMISSION_CURSORS = 1_024;

/** The checked fields every nudge carries, or undefined for a malformed frame. */
function parseNudge(data: unknown): (PermissionNudge & { cursor: number }) | undefined {
  if (
    !isRecord(data) ||
    typeof data.kind !== 'string' ||
    !isPermissionChange(data.kind) ||
    typeof data.id !== 'string' ||
    typeof data.cursor !== 'number' ||
    !Number.isSafeInteger(data.cursor) ||
    data.cursor <= 0
  )
    return undefined;
  return {
    kind: data.kind,
    id: data.id,
    cursor: data.cursor,
    ...(typeof data.message === 'string' ? { message: data.message } : {}),
  };
}

export function followHostPermissions(
  channel: RealtimeChannel,
  apply: (nudge: PermissionNudge) => void,
  resync: () => void,
  /**
   * HS2-5Z8HY5: every permission event of this host, which the caller routes to its owner or machine
   * scope. Once the host advertises the topic, the legacy change stream's permission events are ignored.
   */
  applyMachine?: (nudge: MachinePermissionNudge) => void,
) {
  const observed = new Set<number>();
  const available = () => channel.topicAvailable(HOST_PERMISSIONS_TOPIC) === true;
  const machineAvailable = () => channel.topicAvailable(HOST_MACHINE_PERMISSIONS_TOPIC) === true;
  const healthy = () => available() && (channel.status === 'open' || channel.status === 'polling');
  let supported = available();
  let machineSupported = machineAvailable();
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
    machineSupported ||= machineAvailable();
    if (healthy()) resync();
  });
  const unfollow = channel.subscribe(HOST_PERMISSIONS_TOPIC, {
    onEvent({ data }) {
      const nudge = parseNudge(data);
      if (!healthy() || !nudge || !accept(nudge.cursor)) return;
      supported = true;
      apply(nudge);
    },
    onReset() {
      observed.clear();
      if (healthy()) resync();
    },
  });
  const unfollowMachine =
    applyMachine &&
    channel.subscribe(HOST_MACHINE_PERMISSIONS_TOPIC, {
      onEvent({ data }) {
        const nudge = parseNudge(data);
        if (!machineAvailable() || !nudge || !isRecord(data) || typeof data.store !== 'string') return;
        machineSupported = true;
        applyMachine({ ...nudge, store: data.store });
      },
    });
  if (healthy()) resync();

  return {
    isSupported: () => supported || available(),
    /** HS2-5Z8HY5: the host channel carries every permission event, so the legacy stream's are ignored. */
    machineSupported: () => applyMachine !== undefined && (machineSupported || machineAvailable()),
    acceptLegacy: (nudge: PermissionNudge) => accept(nudge.cursor),
    stop() {
      unwatch();
      unfollow();
      unfollowMachine?.();
    },
  };
}
