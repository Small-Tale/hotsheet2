/**
 * Activity events that no conversation claimed yet (HS2-SX3DDS). An activity can arrive before the
 * connection re-read that names its session: the re-read after `drive_updated` is asynchronous,
 * and once the real-time channels split (docs/40-realtime-channels.md) the two travel on different
 * channels with no order between them. Such an activity waits here, bounded, and is retried after
 * the next re-read; conversations drop a repeated activity id, so a retry is harmless.
 */

/** The most activities held per project; the oldest go first. */
export const PENDING_ACTIVITY_LIMIT = 32;
/** How long an unclaimed activity stays retryable. */
export const PENDING_ACTIVITY_TTL_MS = 60_000;

interface Held<T> {
  item: T;
  at: number;
}

export class PendingActivities<T> {
  private readonly byProject = new Map<string, Held<T>[]>();

  /** Keep `item` for a later {@link retry}. */
  hold(projectId: string, item: T, now: number): void {
    const held = this.live(projectId, now);
    held.push({ item, at: now });
    this.byProject.set(projectId, held.slice(-PENDING_ACTIVITY_LIMIT));
  }

  /** Offer each held, unexpired item to `deliver`, oldest first; keep the ones it still declines. */
  retry(projectId: string, now: number, deliver: (item: T) => boolean): void {
    const kept = this.live(projectId, now).filter((held) => !deliver(held.item));
    if (kept.length) this.byProject.set(projectId, kept);
    else this.byProject.delete(projectId);
  }

  /** How many items wait for `projectId`, expired ones included. */
  size(projectId: string): number {
    return this.byProject.get(projectId)?.length ?? 0;
  }

  private live(projectId: string, now: number): Held<T>[] {
    return (this.byProject.get(projectId) ?? []).filter((held) => now - held.at < PENDING_ACTIVITY_TTL_MS);
  }
}

/**
 * Routes activities to conversations whichever order they and the connection read arrive in:
 * `route` adds an activity to its conversation and says whether it found one.
 */
export function createActivityRouter<A>(
  route: (projectId: string, activity: A) => boolean,
  now: () => number = Date.now,
) {
  const pending = new PendingActivities<A>();
  return {
    /** A streamed activity: route it now, or hold it for the next connection read. */
    deliver(projectId: string, activity: A): void {
      if (!route(projectId, activity)) pending.hold(projectId, activity, now());
    },
    /** The project's connections were read: retry what it held. */
    connectionsRead(projectId: string): void {
      pending.retry(projectId, now(), (activity) => route(projectId, activity));
    },
    held: (projectId: string) => pending.size(projectId),
  };
}
