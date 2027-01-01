/**
 * HS2-E0QB55: Drive and first-turn limits fall back to the next provider (HS2-1D2JED, answered
 * CHOICE 2 and CHOICE 3). Pure rules over the checkout's launch availability (HS2-NAR3Y0's
 * `ai/launch-availability` read) and the turn stream's `done` event:
 *
 * - **Drive with no provider override** walks the saved order, passing over a provider that
 *   reads Limited. For each provider it prefers that provider's idle message-capable terminal,
 *   then its Drive chat. The default keeps today's choice (any of its message-capable
 *   terminals, else its Drive chat). When every provider reads Limited the default is used
 *   anyway, since the reading may be stale (CHOICE 7).
 * - **A first turn the provider refused** moves to the next provider: a new default chat or a new
 *   Drive chat whose first turn ended with a limit that the transport showed was refused before
 *   any work (`provider_limit.refused_before_execution`). Any other failure stays where it is,
 *   with the Continue offer.
 * - Nothing here blocks the original provider. It stays a named pick everywhere, and the walk
 *   tries it first again once it no longer reads Limited (the maintainer's note).
 */

import type { ClientTurnEvent, LaunchOutcome, SkippedLaunchProvider, ToolConnection, TurnStreamEnvelope } from './api';
import { type LaunchAvailability, readsLimited } from './continue-offer';
import { launchFallbackToast } from './launch-fallback';

/** The typed limit a failed turn's `done` event carries, with no provider text. */
export interface TurnProviderLimit {
  kind: 'rate_limit' | 'usage_limit';
  resets_at_ms?: number;
  /** True only when the transport showed the turn did no work before the provider refused it. */
  refused_before_execution: boolean;
}

/** The `provider_limit` of a failed `done` event, or `undefined` when absent or malformed. */
export function turnProviderLimit(event: ClientTurnEvent): TurnProviderLimit | undefined {
  if (event.type !== 'done' || event.reason !== 'failed') return undefined;
  const limit = (event as { provider_limit?: unknown }).provider_limit;
  if (!limit || typeof limit !== 'object') return undefined;
  const { kind, resets_at_ms: reset, refused_before_execution: refused } = limit as Record<string, unknown>;
  if ((kind !== 'rate_limit' && kind !== 'usage_limit') || typeof refused !== 'boolean') return undefined;
  return {
    kind,
    refused_before_execution: refused,
    ...(typeof reset === 'number' && Number.isFinite(reset) ? { resets_at_ms: reset } : {}),
  };
}

/** The saved order (from the availability reading), minus `exclude`, split by the Limited reading. */
function walk(availability: LaunchAvailability, exclude: readonly string[], now: number) {
  const available: string[] = [];
  const limited: SkippedLaunchProvider[] = [];
  for (const item of availability.providers) {
    if (exclude.includes(item.tool)) continue;
    if (readsLimited(availability, item.tool, now))
      limited.push({
        tool: item.tool,
        reason: 'limited',
        ...(item.until_ms === undefined ? {} : { until_ms: item.until_ms }),
      });
    else available.push(item.tool);
  }
  return { available, limited };
}

/** The providers a moved first turn may go to, in the saved order: not tried and not Limited. */
export function nextFirstTurnProviders(
  availability: LaunchAvailability,
  tried: readonly string[],
  now: number,
): string[] {
  return walk(availability, tried, now).available;
}

/** One place Drive can go: a provider's message-capable terminal, or its Drive chat. */
export type DriveStep = { tool: string; kind: 'session'; connection: ToolConnection } | { tool: string; kind: 'drive' };

/** The places Drive tries in order, and what the walk passed over. */
export interface DrivePlan {
  steps: DriveStep[];
  launch: LaunchOutcome;
}

function messageable(connections: readonly ToolConnection[], tool: string) {
  return connections.filter(
    (connection) => connection.tool === tool && connection.role === 'main' && connection.actions?.includes('message'),
  );
}

/**
 * The step for one provider. The walked-to backups take only an idle terminal (CHOICE 3); the
 * default keeps today's choice, a busy terminal over a new Drive chat, so an unlimited default
 * Drives exactly as before.
 */
function stepFor(connections: readonly ToolConnection[], tool: string, isDefault: boolean): DriveStep {
  const terminals = messageable(connections, tool),
    idle = [...terminals].reverse().find((connection) => !connection.busy),
    session = idle ?? (isDefault ? terminals.at(-1) : undefined);
  return session ? { tool, kind: 'session', connection: session } : { tool, kind: 'drive' };
}

/**
 * Where Drive goes when the person picked no provider (CHOICE 3). `availability` is the saved
 * order with its readings; without one (the read failed) Drive uses the default as before.
 * `exclude` lists providers a moved first turn already tried: then a walk with nothing left has
 * no steps, rather than starting a provider that already refused.
 */
export function planDefaultDrive(
  availability: LaunchAvailability | undefined,
  defaultTool: string,
  connections: readonly ToolConnection[],
  now: number,
  exclude: readonly string[] = [],
): DrivePlan {
  const launch: LaunchOutcome = { skipped: [], all_limited: false };
  if (!availability) return { steps: [stepFor(connections, defaultTool, true)], launch };
  const ordered: LaunchAvailability = availability.providers.some((item) => item.tool === defaultTool)
    ? availability
    : { providers: [{ tool: defaultTool, state: 'unknown' }, ...availability.providers] };
  const { available, limited } = walk(ordered, exclude, now);
  launch.skipped = limited;
  if (available.length === 0) {
    if (exclude.length > 0) return { steps: [], launch };
    const first = ordered.providers[0]?.tool ?? defaultTool;
    return {
      steps: [stepFor(connections, first, first === defaultTool)],
      launch: { skipped: limited.filter((item) => item.tool !== first), all_limited: true },
    };
  }
  return { steps: available.map((tool) => stepFor(connections, tool, tool === defaultTool)), launch };
}

/** Where the sidebar's Drive button says Drive will go when no provider override is set. */
export interface DefaultDriveChoice {
  /** The walk's first step: the provider and the place Drive tries first. */
  step: DriveStep;
  /** The Limited providers the walk passes over ahead of `step`, in the saved order. */
  passedOver: SkippedLaunchProvider[];
  /** Every provider reads Limited, so Drive uses the first one anyway (CHOICE 7). */
  allLimited: boolean;
}

/**
 * HS2-99S0ME (the maintainer's CHOICE 1, option B): the provider the sidebar's Drive button names
 * when no provider override is set. It is the first step of {@link planDefaultDrive}, the same
 * walk a press takes, so the label never names a provider Drive will pass over. Without a reading
 * (not read yet, or the read failed) it is the default, as Drive would use.
 */
export function defaultDriveChoice(
  availability: LaunchAvailability | undefined,
  defaultTool: string,
  connections: readonly ToolConnection[],
  now: number,
): DefaultDriveChoice {
  const plan = planDefaultDrive(availability, defaultTool, connections, now),
    step = plan.steps[0] ?? { tool: defaultTool, kind: 'drive' as const },
    order = availability?.providers.map((item) => item.tool) ?? [],
    at = order.indexOf(step.tool),
    passedOver = plan.launch.all_limited ? [] : plan.launch.skipped.filter((item) => order.indexOf(item.tool) < at);
  return { step, passedOver, allLimited: plan.launch.all_limited };
}

/** The one toast for a moved first turn: where it went and why the refusing provider was left. */
export function movedFirstTurnToast(
  started: string,
  from: string,
  limit: TurnProviderLimit,
  label: (tool: string) => string,
  now = Date.now(),
  locale?: string,
): string | undefined {
  return launchFallbackToast(
    started,
    {
      skipped: [
        {
          tool: from,
          reason: 'limited',
          ...(limit.resets_at_ms === undefined ? {} : { until_ms: limit.resets_at_ms }),
        },
      ],
      all_limited: false,
    },
    label,
    now,
    locale,
  );
}

/** A first turn that may move to the next provider when its provider refuses it. */
export interface FirstTurnWatch {
  projectId: string;
  connectionId: string;
  /** The turn's correlation id, when the request carried one. */
  turnId?: string;
  tool: string;
  /** What the person (or Drive) sent; the moved turn sends it again, unchanged. */
  content: string;
  kind: 'chat' | 'drive';
  /** Providers this turn already tried, the current one included. */
  tried: readonly string[];
}

/**
 * The first turns being watched, by connection. A watched turn's `done` event ends the watch;
 * `take` returns the watch and its limit only when the provider refused the turn before any work.
 */
export function createFirstTurnWatches() {
  const watches = new Map<string, FirstTurnWatch>();
  return {
    watch(watch: FirstTurnWatch) {
      watches.set(watch.connectionId, watch);
    },
    forget(connectionId: string) {
      watches.delete(connectionId);
    },
    has(connectionId: string) {
      return watches.has(connectionId);
    },
    take(envelope: TurnStreamEnvelope): { watch: FirstTurnWatch; limit: TurnProviderLimit } | undefined {
      const watch = watches.get(envelope.connection_id);
      if (!watch || envelope.event.type !== 'done') return undefined;
      // A late `done` of an earlier turn on the same connection is not this turn's.
      if (watch.turnId && envelope.turn_id && watch.turnId !== envelope.turn_id) return undefined;
      watches.delete(envelope.connection_id);
      const limit = turnProviderLimit(envelope.event);
      return limit?.refused_before_execution ? { watch, limit } : undefined;
    },
  };
}
export type FirstTurnWatches = ReturnType<typeof createFirstTurnWatches>;
