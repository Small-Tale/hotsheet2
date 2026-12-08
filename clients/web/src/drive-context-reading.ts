import { signal } from 'kerfjs';

import { formatConversationTokensCompact } from './ai-conversation';
import type { ChangeEvent, DriveContextUsage, DriveProviderUsage } from './api';

/**
 * HS2-RH6AJ3: how the driven chat shows its conversation context reading (HS2-6ZBZ9V). It shows only
 * what the provider reported: no reading without a token count, and no window, fill or percentage
 * unless the provider reported the window.
 */
export interface ContextReadingView {
  usedTokens: number;
  windowTokens?: number;
  /** used / window, capped at 1; only with a reported window. */
  fill?: number;
  /** brand, then warning at 80% and danger at 95% of the window. */
  tone: 'brand' | 'warning' | 'danger';
  /** The trigger's quiet text: "38K / 272K", or "38K context" without a window. */
  text: string;
  /** The menu heading and spoken value: "Context 38,400 of 272,000 tokens (14%)". */
  title: string;
}

export const CONTEXT_WARNING_FILL = 0.8;
/**
 * Below this drawer width the trigger keeps the ring and drops the text. The drawer's TabBar end zone
 * never shrinks, and Kerf's `onFitChange` cannot tell drawer bars apart (HS2-HPDX81), so the decision
 * uses the app-owned drawer width.
 */
export const CONTEXT_TEXT_MIN_DRAWER_WIDTH = 720;
export const CONTEXT_DANGER_FILL = 0.95;

export function contextReadingView(context: DriveContextUsage | null | undefined): ContextReadingView | undefined {
  if (!context || context.availability === 'unavailable' || context.availability === 'unsupported') return;
  const used = context.used_tokens;
  if (used === null) return;
  const window = context.context_window_tokens ?? undefined;
  const exact = (value: number) => value.toLocaleString('en-US');
  if (window === undefined)
    return {
      usedTokens: used,
      tone: 'brand',
      text: `${formatConversationTokensCompact(used)} context`,
      title: `Context ${exact(used)} tokens`,
    };
  const fill = Math.min(1, used / window);
  return {
    usedTokens: used,
    windowTokens: window,
    fill,
    tone: fill >= CONTEXT_DANGER_FILL ? 'danger' : fill >= CONTEXT_WARNING_FILL ? 'warning' : 'brand',
    text: `${formatConversationTokensCompact(used)} / ${formatConversationTokensCompact(window)}`,
    title: `Context ${exact(used)} of ${exact(window)} tokens (${Math.round((used / window) * 100)}%)`,
  };
}

/** Reads one connection's reading; `projectId` is the browser project the chat belongs to. */
export type DriveUsageReader = (projectId: string, connectionId: string) => Promise<DriveProviderUsage>;

const key = (projectId: string, connectionId: string) => JSON.stringify([projectId, connectionId]);

/**
 * The open chats' latest readings, keyed by project and connection. A chat's first render reads its
 * connection once (`ensure`); afterwards only a `drive_provider_usage` change event for that
 * connection rereads it, so nothing polls. Reads of one connection never overlap: a request that
 * arrives while one is in flight reruns once it settles, and the newest answer wins.
 */
export function createDriveContextReadings(read: DriveUsageReader) {
  const readings = signal<Readonly<Record<string, DriveContextUsage | null>>>({});
  const inFlight = new Map<string, Promise<void>>();
  const again = new Set<string>();
  const known = new Set<string>();
  let generation = 0;
  function refresh(projectId: string, connectionId: string): Promise<void> {
    const id = key(projectId, connectionId);
    const pending = inFlight.get(id);
    if (pending) {
      again.add(id);
      return pending;
    }
    const epoch = generation;
    const operation = (async () => {
      do {
        again.delete(id);
        try {
          const usage = await read(projectId, connectionId);
          if (epoch !== generation || !known.has(id)) return;
          readings.value = { ...readings.peek(), [id]: usage.observation?.context ?? null };
        } catch {
          // A failed read keeps the last reading; the next change event reads again.
        }
      } while (again.has(id) && epoch === generation && known.has(id));
    })().finally(() => {
      inFlight.delete(id);
    });
    inFlight.set(id, operation);
    return operation;
  }
  return {
    readings,
    /** The chat's current reading, if it has one. */
    reading(projectId: string, connectionId: string): DriveContextUsage | undefined {
      return readings.value[key(projectId, connectionId)] ?? undefined;
    },
    /** Read a chat's connection the first time it shows. */
    ensure(projectId: string, connectionId: string): Promise<void> | undefined {
      const id = key(projectId, connectionId);
      if (known.has(id)) return;
      known.add(id);
      return refresh(projectId, connectionId);
    },
    /** Reread the connections a project's change events name. */
    applyEvents(projectId: string, events: readonly ChangeEvent[]): Promise<void> | undefined {
      const ids = new Set(
        events
          .filter((event) => event.kind === 'drive_provider_usage' && known.has(key(projectId, event.id)))
          .map((event) => event.id),
      );
      if (ids.size === 0) return;
      return Promise.all(Array.from(ids, (id) => refresh(projectId, id))).then(() => undefined);
    },
    /**
     * Keep exactly the open chats: read each new one once and forget the rest, as the server forgets
     * a closed connection's reading.
     */
    retain(open: ReadonlyArray<readonly [projectId: string, connectionId: string]>) {
      const ids = new Set(open.map(([projectId, connectionId]) => key(projectId, connectionId)));
      for (const id of Array.from(known)) {
        if (ids.has(id)) continue;
        const [projectId, connectionId] = JSON.parse(id) as [string, string];
        this.forget(projectId, connectionId);
      }
      for (const [projectId, connectionId] of open) void this.ensure(projectId, connectionId);
    },
    /** Reread a project's open chats after a stream outage or overflow may have dropped events. */
    resync(projectId: string): Promise<void> {
      const ids = Array.from(known, (id) => JSON.parse(id) as [string, string]).filter(
        ([owner]) => owner === projectId,
      );
      return Promise.all(ids.map(([owner, connectionId]) => refresh(owner, connectionId))).then(() => undefined);
    },
    /** Forget a closed chat's reading, as the server does. */
    forget(projectId: string, connectionId: string) {
      const id = key(projectId, connectionId);
      known.delete(id);
      again.delete(id);
      if (!(id in readings.peek())) return;
      readings.value = Object.fromEntries(Object.entries(readings.peek()).filter(([entry]) => entry !== id));
    },
    dispose() {
      generation++;
      known.clear();
      again.clear();
      readings.value = {};
    },
  };
}
export type DriveContextReadings = ReturnType<typeof createDriveContextReadings>;
