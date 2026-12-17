import type { SemanticTone } from '@kerfjs/ui/badge';

/**
 * Batch integration state in the Workers view (HS2-S76HW1): the worker view's `batches` member,
 * which `coordination status` and `coordination batch-status` report headless (HS2-9G0M3V), and the
 * banners the Workers view shows for it.
 */

export type WorkerBatchState = 'integrating' | 'aborted' | 'ci' | 'green' | 'red' | 'promoted' | 'restaged';

export interface WorkerBatchMember {
  ticket: { connection_id: string; native_id: string };
  slug: string;
}

export interface WorkerBatch {
  id: string;
  state: WorkerBatchState;
  opened_at: number;
  members: WorkerBatchMember[];
  run: string | null;
  follow_ups: string[];
  abort_reason: string | null;
}

export interface WorkerBatches {
  effective_strategy: string;
  breaker_tripped: { at: number; reason: string } | null;
  active: WorkerBatch[];
}

const STATES: readonly WorkerBatchState[] = ['integrating', 'aborted', 'ci', 'green', 'red', 'promoted', 'restaged'];

function object(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined;
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value !== '' ? value : undefined;
}

function member(value: unknown): WorkerBatchMember | undefined {
  const item = object(value),
    ticket = object(item?.ticket),
    connection = text(ticket?.connection_id),
    native = text(ticket?.native_id),
    slug = text(item?.slug);
  return connection && native && slug ? { ticket: { connection_id: connection, native_id: native }, slug } : undefined;
}

function batch(value: unknown): WorkerBatch | undefined {
  const item = object(value);
  const id = text(item?.id),
    state = item?.state,
    openedAt = item?.opened_at,
    members = item?.members;
  if (
    !item ||
    !id ||
    !STATES.includes(state as WorkerBatchState) ||
    !Number.isSafeInteger(openedAt) ||
    !Array.isArray(members)
  )
    return undefined;
  const parsedMembers = members.map(member);
  if (parsedMembers.some((entry) => entry === undefined)) return undefined;
  const followUps = item.follow_ups === undefined ? [] : item.follow_ups;
  if (!Array.isArray(followUps) || followUps.some((slug) => text(slug) === undefined)) return undefined;
  return {
    id,
    state: state as WorkerBatchState,
    opened_at: openedAt as number,
    members: parsedMembers as WorkerBatchMember[],
    run: text(item.run) ?? null,
    follow_ups: followUps as string[],
    abort_reason: text(item.abort_reason) ?? null,
  };
}

/**
 * The worker view's `batches` member, or `undefined` when it is absent (no batch was ever opened,
 * or a server older than HS2-S76HW1) or malformed. Read leniently like `speculation`: unusable
 * batch facts hide the banners and never make the Workers view unavailable.
 */
export function parseWorkerBatches(value: unknown): WorkerBatches | undefined {
  const item = object(value);
  const strategy = text(item?.effective_strategy),
    active = item?.active;
  if (!item || !strategy || !Array.isArray(active)) return undefined;
  const batches = active.map(batch);
  if (batches.some((entry) => entry === undefined)) return undefined;
  let tripped: WorkerBatches['breaker_tripped'] = null;
  if (item.breaker_tripped !== undefined) {
    const trip = object(item.breaker_tripped),
      at = trip?.at,
      reason = text(trip?.reason);
    if (!Number.isSafeInteger(at) || !reason) return undefined;
    tripped = { at: at as number, reason };
  }
  return { effective_strategy: strategy, breaker_tripped: tripped, active: batches as WorkerBatch[] };
}

/** One Workers-view banner for batch state, rendered with Kerf `StateBanner`. */
export interface WorkerBatchBanner {
  key: string;
  tone: SemanticTone;
  title: string;
  detail: string;
}

const STATE_LABEL: Record<WorkerBatchState, string> = {
  integrating: 'Integrating',
  aborted: 'Aborted',
  ci: 'Waiting for CI',
  green: 'Green',
  red: 'Red',
  promoted: 'Promoted',
  restaged: 'Restaged',
};

const STATE_TONE: Record<WorkerBatchState, SemanticTone> = {
  integrating: 'info',
  aborted: 'warning',
  ci: 'info',
  green: 'success',
  red: 'danger',
  promoted: 'success',
  restaged: 'warning',
};

function ticketCount(count: number): string {
  return count === 1 ? '1 ticket' : `${count} tickets`;
}

/**
 * The banners for one source's batch state, newest concern first: a tripped circuit breaker, then
 * each unfinished batch, oldest first. Every fact shown comes from the worker view; nothing is
 * inferred from branch names or commit messages.
 */
export function workerBatchBanners(batches: WorkerBatches | undefined, formatTime: (seconds: number) => string) {
  if (!batches) return [];
  const banners: WorkerBatchBanner[] = [];
  if (batches.breaker_tripped)
    banners.push({
      key: 'breaker',
      tone: 'warning',
      title: 'Batch integration paused',
      detail: `Circuit breaker tripped ${formatTime(batches.breaker_tripped.at)}: ${batches.breaker_tripped.reason}. Integrating one ticket at a time until main is green.`,
    });
  for (const entry of batches.active) {
    const facts = [
      `${ticketCount(entry.members.length)}: ${entry.members.map((item) => item.slug).join(', ')}`,
      ...(entry.run ? [`CI run ${entry.run}`] : []),
      ...(entry.follow_ups.length > 0 ? [`Follow-ups: ${entry.follow_ups.join(', ')}`] : []),
      ...(entry.abort_reason ? [entry.abort_reason] : []),
    ];
    banners.push({
      key: `batch:${entry.id}`,
      tone: STATE_TONE[entry.state],
      title: `Batch ${entry.id} · ${STATE_LABEL[entry.state]}`,
      detail: facts.join(' · '),
    });
  }
  return banners;
}
