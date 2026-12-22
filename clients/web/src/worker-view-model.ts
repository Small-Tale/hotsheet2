import type { TicketRow } from './api';
import type { WorkspaceSort, WorkspaceSortDirection } from './components/workspace-header';
import { isNativeStoreSource, type NativeStoreSource } from './new-ticket-source';
import { ServerResponseShapeError } from './server-response-parsers';
import { isTicketGroupId } from './ticket-groups';
import { parseWorkerBatches, type WorkerBatches } from './worker-batches';
import { parseWorkerLocation, type WorkerLocation } from './worker-location';
import { parseWorkerSpeculation, type WorkerSpeculation } from './worker-provisional';
import { compareWorkspaceTickets } from './workspace-ticket-sort';

export interface WorkerTicketRef {
  connection_id: string;
  native_id: string;
}

export interface WorkerTicket {
  ticket: WorkerTicketRef;
  slug: string | null;
  assignment_id: string | null;
  assignment_phase:
    | 'offered'
    | 'accepted'
    | 'handoff'
    | 'verifying'
    | 'integrating'
    | 'suspended_integration'
    | 'ci'
    | 'done'
    | 'blocked'
    | null;
  claim_expires_at: number | null;
  started_phase: string | null;
  eta_at: string | null;
  awaiting_shipping?: boolean;
}

export interface PlannedWorkerTicket {
  entry: { operation: string; worker: string; generation: string; ticket: WorkerTicketRef; slug: string };
  reasons: string[];
}

/** HS2-6WFCZR: a dispatcher-recorded refusal of one exact worker request. */
export interface WorkerRequestRefusal {
  slug: string;
  reason: string;
  detail: string | null;
}

/** HS2-6WFCZR: a worker session's stated preferences; empty lists when none are stated. */
export interface WorkerPreferences {
  prefer: string[];
  only: string[];
  avoid: string[];
  request: string | null;
  refusal: WorkerRequestRefusal | null;
}

/** HS2-6WFCZR: the dispatcher-facing match of one worker's preferences against the queue. */
export interface WorkerMatching {
  candidates: Array<{ slug: string; preferred: boolean }>;
  idle_reason: string | null;
  request: { slug: string; reasons: string[] } | null;
}

export interface WorkerPreferenceChip {
  kind: 'only' | 'prefer' | 'avoid';
  filter: string;
  label: string;
}

export interface WorkerRow {
  id: string;
  role: 'integrator' | 'dispatcher' | 'worker' | null;
  generation: string | null;
  parent: string | null;
  label: string;
  tool: string | null;
  connection_kind: string | null;
  connection_id: string | null;
  connection_available: boolean | null;
  observed_alive: boolean | null;
  process_busy: boolean | null;
  availability: 'live' | 'disconnected' | 'unresolved_claim_holder' | 'unbound_connection';
  lease_expires_at: number | null;
  tickets: WorkerTicket[];
  planned: PlannedWorkerTicket[];
  /** HS2-NEY1QH: the recorded strategy of an integrator session; absent from older servers. */
  integration_strategy?: string | null;
  /** HS2-6WFCZR: absent from older servers and for workers that state none. */
  preferences?: WorkerPreferences | null;
  matching?: WorkerMatching | null;
  /** HS2-F27PB6: the server-validated checkout; absent from older servers and unreported sessions. */
  location?: WorkerLocation | null;
}

/** HS2-83KFB5: why a ticket source's workers are not shown. */
export type WorkerCoverageReason = 'unsupported' | 'failed_read' | 'unobserved';

/** One uncovered ticket source, keyed by connection id (HS2-83KFB5). */
export interface WorkerCoverageGap {
  connection_id: string;
  name: string;
  provider: string;
  reason: WorkerCoverageReason;
  details: string[];
}

/** HS2-JXQJKR: a ready ticket excluded by live idle workers for the fairness delay. */
export interface StarvingTicket {
  slug: string;
  unmatched_since: number;
  age_seconds: number;
}

export interface WorkerView {
  cursor: string;
  project_id: string;
  source_id: string;
  workers: WorkerRow[];
  uncovered_sources: string[];
  /** Absent from servers older than HS2-83KFB5; `uncovered_sources` is the fallback. */
  coverage_gaps?: WorkerCoverageGap[];
  connection_coverage: boolean;
  cadence?: WorkerCadence;
  /** HS2-15VJSS: the effective strategy's release train (HS2-RCKZSE); absent without one. */
  train?: WorkerTrain;
  /** HS2-N8H97X: provisional assignments (HS2-2SJPCH); absent when the pool never reserved any. */
  speculation?: WorkerSpeculation;
  /** HS2-S76HW1: batch integration state; absent until a batch was ever opened, or when malformed. */
  batches?: WorkerBatches;
  /** HS2-6HP49D: both absent on older hosts; an explicit empty array is unrestricted. */
  focused_milestones?: string[];
  excluded_queue_count?: number;
  /** HS2-JXQJKR: omitted when no ticket has crossed the fairness delay. */
  starving_tickets?: StarvingTicket[];
  /**
   * Expired workers that hold no assignment, claim, plan entry or live connection (HS2-V9BXWF). The
   * default view hides them and reports only this count; an `include_past` read lists them in
   * `workers` too (HS2-CPBSG9). Absent from servers older than HS2-V9BXWF.
   */
  past_workers?: number;
}

export interface WorkerCadence {
  goal_minutes: number;
  last_green_main_at: number | null;
  next_target_at: number | null;
  oldest_staging_at: number | null;
  staging_age_seconds: number | null;
  ci_failures_since_promotion: number;
  correction_wall_seconds: number | null;
  tickets_promoted_in_goal_window: number;
  ready_batch: string | null;
  action: string;
  missed_goal_reason: string | null;
}

function cadence(value: unknown): WorkerCadence {
  const item = record(value);
  const goal = item.goal_minutes;
  const failures = item.ci_failures_since_promotion;
  const promoted = item.tickets_promoted_in_goal_window;
  if (
    typeof goal !== 'number' ||
    !Number.isInteger(goal) ||
    goal < 1 ||
    typeof failures !== 'number' ||
    !Number.isInteger(failures) ||
    failures < 0 ||
    typeof promoted !== 'number' ||
    !Number.isInteger(promoted) ||
    promoted < 0
  )
    throw new ServerResponseShapeError('worker cadence');
  return {
    goal_minutes: goal,
    last_green_main_at: nullableNumber(item.last_green_main_at),
    next_target_at: nullableNumber(item.next_target_at),
    oldest_staging_at: nullableNumber(item.oldest_staging_at),
    staging_age_seconds: nullableNumber(item.staging_age_seconds),
    ci_failures_since_promotion: failures,
    correction_wall_seconds: nullableNumber(item.correction_wall_seconds),
    tickets_promoted_in_goal_window: promoted,
    ready_batch: nullableString(item.ready_batch),
    action: string(item.action),
    missed_goal_reason: nullableString(item.missed_goal_reason),
  };
}

/** HS2-15VJSS: why an open departure cannot leave yet. */
export type WorkerTrainBlocked = 'no_staged_work' | 'tip_in_ci' | 'red_tip';

/** The departure a promotion may use now (HS2-RCKZSE). Times are Unix seconds. */
export interface WorkerTrainDeparture {
  id: string;
  source: 'schedule' | 'command';
  at: number;
  /** Earlier scheduled occurrences this departure covers; 0 when none. */
  coalesced: number;
}

/** HS2-15VJSS: the release train as the Workers view reports it; optional members read as null. */
export interface WorkerTrain {
  scheduled: boolean;
  open_departure: WorkerTrainDeparture | null;
  next_departure_at: number | null;
  ready_batch: string | null;
  ready_commit: string | null;
  pending_tickets: string[];
  blocked: WorkerTrainBlocked | null;
  last_train: string | null;
}

const TRAIN_BLOCKED: readonly WorkerTrainBlocked[] = ['no_staged_work', 'tip_in_ci', 'red_tip'];

function trainError(): never {
  throw new ServerResponseShapeError('worker release train');
}

function trainInteger(value: unknown, minimum = 0): number {
  if (typeof value === 'number' && Number.isSafeInteger(value) && value >= minimum) return value;
  return trainError();
}

function trainText(value: unknown): string {
  if (typeof value === 'string' && value) return value;
  return trainError();
}

/** Absent and null both read as null; any other member must have its declared type. */
function optional<T>(value: unknown, parse: (value: unknown) => T): T | null {
  return value === undefined || value === null ? null : parse(value);
}

/** HS2-15VJSS: one departure, as the train reports it and as Depart Now's REST route answers. */
export function parseWorkerTrainDeparture(value: unknown): WorkerTrainDeparture {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return trainError();
  const item = value as Record<string, unknown>;
  if (item.source !== 'schedule' && item.source !== 'command') return trainError();
  return {
    id: trainText(item.id),
    source: item.source,
    at: trainInteger(item.at),
    coalesced: item.coalesced === undefined ? 0 : trainInteger(item.coalesced),
  };
}

/** HS2-15VJSS: the release train, strictly like `cadence`: a malformed train is an unavailable view. */
export function parseWorkerTrain(value: unknown): WorkerTrain {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return trainError();
  const item = value as Record<string, unknown>;
  if (typeof item.scheduled !== 'boolean' || !Array.isArray(item.pending_tickets)) return trainError();
  const blocked = optional(item.blocked, (raw) =>
    (TRAIN_BLOCKED as readonly unknown[]).includes(raw) ? (raw as WorkerTrainBlocked) : trainError(),
  );
  return {
    scheduled: item.scheduled,
    open_departure: optional(item.open_departure, parseWorkerTrainDeparture),
    next_departure_at: optional(item.next_departure_at, (raw) => trainInteger(raw)),
    ready_batch: optional(item.ready_batch, trainText),
    ready_commit: optional(item.ready_commit, trainText),
    pending_tickets: item.pending_tickets.map(trainText),
    blocked,
    last_train: optional(item.last_train, trainText),
  };
}

function record(value: unknown): Record<string, unknown> {
  if (value && typeof value === 'object' && !Array.isArray(value)) return value as Record<string, unknown>;
  throw new ServerResponseShapeError('worker view');
}
function string(value: unknown): string {
  if (typeof value === 'string') return value;
  throw new ServerResponseShapeError('worker view');
}
function nullableString(value: unknown): string | null {
  return value === null ? null : string(value);
}
function nullableNumber(value: unknown): number | null {
  if (value === null) return null;
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  throw new ServerResponseShapeError('worker view');
}
function nullableBoolean(value: unknown): boolean | null {
  if (value === null || typeof value === 'boolean') return value;
  throw new ServerResponseShapeError('worker view');
}
function array<T>(value: unknown, parse: (item: unknown) => T): T[] {
  if (!Array.isArray(value)) throw new ServerResponseShapeError('worker view');
  return value.map(parse);
}
function ticketRef(value: unknown): WorkerTicketRef {
  const item = record(value);
  return { connection_id: string(item.connection_id), native_id: string(item.native_id) };
}
function workerTicket(value: unknown): WorkerTicket {
  const item = record(value);
  const phase = nullableString(item.assignment_phase);
  if (item.awaiting_shipping !== undefined && typeof item.awaiting_shipping !== 'boolean')
    throw new ServerResponseShapeError('worker view');
  if (
    phase !== null &&
    ![
      'offered',
      'accepted',
      'handoff',
      'verifying',
      'integrating',
      'suspended_integration',
      'ci',
      'done',
      'blocked',
    ].includes(phase)
  )
    throw new ServerResponseShapeError('worker view');
  return {
    ticket: ticketRef(item.ticket),
    slug: nullableString(item.slug),
    assignment_id: nullableString(item.assignment_id),
    assignment_phase: phase as WorkerTicket['assignment_phase'],
    claim_expires_at: nullableNumber(item.claim_expires_at),
    started_phase: nullableString(item.started_phase),
    eta_at: nullableString(item.eta_at),
    ...(item.awaiting_shipping === true ? { awaiting_shipping: true } : {}),
  };
}
function plannedTicket(value: unknown): PlannedWorkerTicket {
  const item = record(value),
    entry = record(item.entry);
  return {
    entry: {
      operation: string(entry.operation),
      worker: string(entry.worker),
      generation: string(entry.generation),
      ticket: ticketRef(entry.ticket),
      slug: string(entry.slug),
    },
    reasons: array(item.reasons, string),
  };
}
function optionalStrings(value: unknown): string[] {
  return value === undefined ? [] : array(value, string);
}
function preferences(value: unknown): WorkerPreferences | null {
  if (value === undefined || value === null) return null;
  const item = record(value),
    refusal = item.refusal === undefined || item.refusal === null ? null : record(item.refusal);
  return {
    prefer: optionalStrings(item.prefer),
    only: optionalStrings(item.only),
    avoid: optionalStrings(item.avoid),
    request: item.request === undefined ? null : nullableString(item.request),
    refusal: refusal && {
      slug: string(refusal.slug),
      reason: string(refusal.reason),
      detail: refusal.detail === undefined ? null : nullableString(refusal.detail),
    },
  };
}
function matching(value: unknown): WorkerMatching | null {
  if (value === undefined || value === null) return null;
  const item = record(value),
    request = item.request === undefined || item.request === null ? null : record(item.request);
  return {
    candidates: array(item.candidates, (candidate) => {
      const entry = record(candidate);
      if (typeof entry.preferred !== 'boolean') throw new ServerResponseShapeError('worker view');
      return { slug: string(entry.slug), preferred: entry.preferred };
    }),
    idle_reason: item.idle_reason === undefined ? null : nullableString(item.idle_reason),
    request: request && { slug: string(request.slug), reasons: array(request.reasons, string) },
  };
}
/** HS2-F27PB6: read leniently; a malformed location only hides that worker's location. */
function lenientLocation(value: unknown): WorkerLocation | null {
  try {
    return parseWorkerLocation(value);
  } catch {
    return null;
  }
}
function worker(value: unknown): WorkerRow {
  const item = record(value),
    role = nullableString(item.role),
    availability = string(item.availability);
  if (role !== null && !['integrator', 'dispatcher', 'worker'].includes(role))
    throw new ServerResponseShapeError('worker view');
  if (!['live', 'disconnected', 'unresolved_claim_holder', 'unbound_connection'].includes(availability))
    throw new ServerResponseShapeError('worker view');
  return {
    id: string(item.id),
    role: role as WorkerRow['role'],
    generation: nullableString(item.generation),
    parent: nullableString(item.parent),
    label: string(item.label),
    tool: nullableString(item.tool),
    connection_kind: nullableString(item.connection_kind),
    connection_id: nullableString(item.connection_id),
    connection_available: nullableBoolean(item.connection_available),
    observed_alive: nullableBoolean(item.observed_alive),
    process_busy: nullableBoolean(item.process_busy),
    availability: availability as WorkerRow['availability'],
    lease_expires_at: nullableNumber(item.lease_expires_at),
    tickets: array(item.tickets, workerTicket),
    planned: array(item.planned, plannedTicket),
    integration_strategy: item.integration_strategy === undefined ? null : nullableString(item.integration_strategy),
    preferences: preferences(item.preferences),
    matching: matching(item.matching),
    location: lenientLocation(item.location),
  };
}

/** HS2-6WFCZR: one chip per stated filter, strict filters first, e.g. `only: glance`. */
export function workerPreferenceChips(preferences: WorkerPreferences | null | undefined): WorkerPreferenceChip[] {
  if (!preferences) return [];
  const chips = (kind: WorkerPreferenceChip['kind'], filters: readonly string[]) =>
    filters.map((filter) => ({ kind, filter, label: `${kind}: ${filter.slice(filter.indexOf(':') + 1)}` }));
  return [
    ...chips('only', preferences.only),
    ...chips('avoid', preferences.avoid),
    ...chips('prefer', preferences.prefer),
  ];
}

/** Human-facing work admission reasons, keeping unknown older/newer reason codes readable. */
export function workerWorkReason(reason: string): string | undefined {
  if (reason === 'outside_focused_milestones') return 'ticket is outside the project’s focused milestones';
  if (reason === 'dependency_outside_focused_milestones')
    return 'a prerequisite is outside the project’s focused milestones';
  if (reason === 'milestone_focus_unavailable') return 'the project’s work focus is unavailable';
  return undefined;
}

/** HS2-6WFCZR: the pending request line, including a recorded refusal and its detail. */
export function workerRequestStatus(worker: WorkerRow): string | null {
  const request = worker.preferences?.request;
  if (!request) return null;
  const refusal = worker.preferences?.refusal;
  if (refusal && refusal.slug.toLowerCase() === request.toLowerCase())
    return `Request ${request} refused: ${workerWorkReason(refusal.reason) ?? refusal.reason.replace(/_/g, ' ')}${refusal.detail ? ` (${refusal.detail})` : ''}`;
  return `Requested ${request}`;
}

/** HS2-NEY1QH: display name for a registered integration strategy, e.g. `Serial integration`. */
export function integrationStrategyLabel(strategy: string): string {
  const name =
    strategy === 'ci-staged'
      ? 'CI-staged'
      : strategy === 'pr-review'
        ? 'PR review'
        : strategy.charAt(0).toUpperCase() + strategy.slice(1);
  return `${name} integration`;
}

const COVERAGE_REASONS: readonly WorkerCoverageReason[] = ['unsupported', 'failed_read', 'unobserved'];
function coverageGap(value: unknown): WorkerCoverageGap {
  const item = record(value),
    reason = string(item.reason);
  if (!(COVERAGE_REASONS as readonly string[]).includes(reason)) throw new ServerResponseShapeError('worker view');
  return {
    connection_id: string(item.connection_id),
    name: string(item.name),
    provider: string(item.provider),
    reason: reason as WorkerCoverageReason,
    details: array(item.details, string),
  };
}

function starvingTicket(value: unknown): StarvingTicket {
  const item = record(value);
  const slug = string(item.slug);
  const since = item.unmatched_since;
  const age = item.age_seconds;
  if (
    !slug.trim() ||
    typeof since !== 'number' ||
    !Number.isSafeInteger(since) ||
    since < 0 ||
    typeof age !== 'number' ||
    !Number.isSafeInteger(age) ||
    age < 0
  )
    throw new ServerResponseShapeError('worker view');
  return { slug, unmatched_since: since, age_seconds: age };
}

/** A malformed 2xx response is an explicit unavailable state, never an empty worker list. */
export function parseWorkerView(value: unknown): WorkerView {
  const item = record(value);
  let focus: Pick<WorkerView, 'focused_milestones' | 'excluded_queue_count'> = {};
  if (item.focused_milestones !== undefined || item.excluded_queue_count !== undefined) {
    const ids = item.focused_milestones,
      count = item.excluded_queue_count;
    if (
      !Array.isArray(ids) ||
      !ids.every((id): id is string => typeof id === 'string' && isTicketGroupId(id)) ||
      new Set(ids).size !== ids.length ||
      typeof count !== 'number' ||
      !Number.isSafeInteger(count) ||
      count < 0 ||
      (!ids.length && count !== 0)
    )
      throw new ServerResponseShapeError('worker milestone focus');
    focus = { focused_milestones: ids, excluded_queue_count: count };
  }
  return {
    cursor: string(item.cursor),
    project_id: string(item.project_id),
    source_id: string(item.source_id),
    workers: array(item.workers, worker),
    uncovered_sources: array(item.uncovered_sources, string),
    ...(item.coverage_gaps === undefined ? {} : { coverage_gaps: array(item.coverage_gaps, coverageGap) }),
    ...focus,
    connection_coverage:
      typeof item.connection_coverage === 'boolean'
        ? item.connection_coverage
        : (() => {
            throw new ServerResponseShapeError('worker view');
          })(),
    ...(item.cadence === undefined ? {} : { cadence: cadence(item.cadence) }),
    ...(item.starving_tickets === undefined ? {} : { starving_tickets: array(item.starving_tickets, starvingTicket) }),
    ...(item.train === undefined || item.train === null ? {} : { train: parseWorkerTrain(item.train) }),
    // Read leniently: a malformed speculation member never makes the Workers view unavailable.
    ...(item.speculation === undefined ? {} : { speculation: parseWorkerSpeculation(item.speculation) }),
    // Read leniently too (HS2-S76HW1): malformed batch facts only hide the batch banners.
    ...(() => {
      const batches = parseWorkerBatches(item.batches);
      return batches ? { batches } : {};
    })(),
    // Read leniently like speculation: an unusable count only hides the past-workers control.
    ...(Number.isSafeInteger(item.past_workers) && (item.past_workers as number) >= 0
      ? { past_workers: item.past_workers as number }
      : {}),
  };
}

export function qualifiedWorkerTicket(ref: WorkerTicketRef): string {
  return `${ref.connection_id}:${ref.native_id}`;
}

/** One ticket can have separate durable assignment operations and a live claim. */
export function workerTicketOperationKey(ticket: WorkerTicket): string {
  const qualified = qualifiedWorkerTicket(ticket.ticket);
  return ticket.assignment_id ? `assignment:${qualified}:${ticket.assignment_id}` : `claim:${qualified}`;
}

// HS2-A482J0: The assignment still belongs to the worker in the pool. Its live integration
// is displayed in the integrator's column for that source, without making the worker look busy.
function workersWithLiveIntegration(view: WorkerView, now: number): readonly WorkerRow[] {
  const integrators = view.workers.filter((worker) => worker.role === 'integrator' && worker.availability === 'live');
  if (integrators.length !== 1) return view.workers;
  const [integrator] = integrators;

  const active: WorkerTicket[] = [];
  const workers = view.workers.map((worker) => {
    if (worker === integrator) return worker;
    const integrating = representativeWorkerTickets(worker.tickets, now).filter(
      (ticket) => ticket.assignment_phase === 'integrating' && !ticket.awaiting_shipping,
    );
    if (!integrating.length) return worker;
    active.push(...integrating);
    const moved = new Set(integrating.map((ticket) => qualifiedWorkerTicket(ticket.ticket)));
    return {
      ...worker,
      tickets: worker.tickets.filter((ticket) => !moved.has(qualifiedWorkerTicket(ticket.ticket))),
    };
  });

  return active.length
    ? workers.map((worker) => (worker === integrator ? { ...worker, tickets: [...worker.tickets, ...active] } : worker))
    : workers;
}

/**
 * HS2-CPBSG9: the server's HS2-V9BXWF past-worker rule for one source's row: an expired session
 * (it has a role) with no live connection that holds no ticket and no plan entry.
 */
export function isPastWorker(worker: WorkerRow): boolean {
  return (
    worker.role !== null &&
    worker.availability === 'disconnected' &&
    worker.connection_available !== true &&
    worker.tickets.length === 0 &&
    worker.planned.length === 0
  );
}

/**
 * HS2-CPBSG9: workers that are past in every source that lists them. Read from the raw source rows,
 * before an integrating ticket moves to the integrator's column, so a worker the server keeps as
 * current is never marked past.
 */
export function pastWorkerIds(views: readonly WorkerView[]): Set<string> {
  const past = new Set<string>(),
    current = new Set<string>();
  for (const view of views) for (const worker of view.workers) (isPastWorker(worker) ? past : current).add(worker.id);
  for (const id of current) past.delete(id);
  return past;
}

/**
 * HS2-CPBSG9: the project whose Workers view shows past workers after a toggle press in `projectId`.
 * The choice belongs to one project, so pressing in another project turns it on there.
 */
export function togglePastWorkersFor(shown: string | undefined, projectId: string): string | undefined {
  return shown === projectId ? undefined : projectId;
}

/** HS2-CPBSG9: the past workers the default read hides, summed over the shown sources. */
export function pastWorkerCount(views: readonly WorkerView[]): number {
  return views.reduce((total, view) => total + (view.past_workers ?? 0), 0);
}

/** Merge source-scoped reads into one stable worker identity; duplicate assignments win over plans. */
export function mergeWorkerViews(views: readonly WorkerView[]): WorkerRow[] {
  const rows = new Map<string, WorkerRow>();
  const now = Date.now() / 1000;
  for (const view of views)
    for (const worker of workersWithLiveIntegration(view, now)) {
      const previous = rows.get(worker.id);
      if (!previous) {
        rows.set(worker.id, { ...worker, tickets: [...worker.tickets], planned: [...worker.planned] });
        continue;
      }
      const tickets = new Map(previous.tickets.map((item) => [workerTicketOperationKey(item), item]));
      for (const item of worker.tickets) tickets.set(workerTicketOperationKey(item), item);
      const assigned = new Set([...tickets.values()].map((item) => qualifiedWorkerTicket(item.ticket)));
      const plans = new Map(previous.planned.map((item) => [item.entry.operation, item]));
      for (const item of worker.planned) plans.set(item.entry.operation, item);
      rows.set(worker.id, {
        ...previous,
        ...worker,
        tickets: [...tickets.values()],
        planned: [...plans.values()].filter((item) => !assigned.has(qualifiedWorkerTicket(item.entry.ticket))),
      });
    }
  const ordered = [...rows.values()].sort((a, b) => {
    const rank = (item: WorkerRow) => (item.role === 'integrator' ? 0 : item.role === 'dispatcher' ? 1 : 2);
    return rank(a) - rank(b) || a.label.localeCompare(b.label) || a.id.localeCompare(b.id);
  });
  for (let index = 0; index < ordered.length; index += 1) {
    const worker = ordered[index];
    if (!worker?.parent) continue;
    const parent = ordered.findIndex((item) => item.id === worker.parent);
    if (parent < 0 || parent === index - 1) continue;
    ordered.splice(index, 1);
    ordered.splice(parent < index ? parent + 1 : parent, 0, worker);
  }
  return ordered;
}

export type WorkerGroupKind =
  'integrating' | 'waiting' | 'remote-ci' | 'offered' | 'working' | 'assigned' | 'handoff' | 'unresolved' | 'planned';
export interface WorkerGroup {
  kind: WorkerGroupKind;
  label: string;
  tickets: Array<{ ref: WorkerTicketRef; slug: string; assignment?: WorkerTicket; plan?: PlannedWorkerTicket }>;
}

/** Lower is more advanced; a review-returned `blocked` operation is superseded by its correction. */
function workerTicketRank(ticket: WorkerTicket, now: number): number {
  switch (ticket.assignment_phase) {
    case 'integrating':
    case 'suspended_integration':
      return 0;
    case 'ci':
      return 1;
    case 'handoff':
    case 'verifying':
      return 2;
    case 'accepted':
      return 4;
    case 'offered':
      return 5;
    case 'done':
      return 6;
    case 'blocked':
      return 8;
    case null:
      return ticket.claim_expires_at !== null && ticket.claim_expires_at > now ? 3 : 7;
  }
}

/**
 * HS2-8SZBJJ: the server keeps one record per assignment operation and live claim, so one
 * qualified ticket can arrive several times for one worker. A Worker Column shows it once:
 * the most advanced record wins (integrating, remote CI, handoff, live claim, accepted,
 * offered, done, expired claim, then blocked), ties go to the later assignment id, and
 * that record decides the section. The same ticket under another worker is unaffected.
 */
function representativeWorkerTickets(tickets: readonly WorkerTicket[], now: number): WorkerTicket[] {
  const best = new Map<string, WorkerTicket>();
  for (const ticket of tickets) {
    const key = qualifiedWorkerTicket(ticket.ticket),
      previous = best.get(key);
    if (!previous) {
      best.set(key, ticket);
      continue;
    }
    const order =
      workerTicketRank(ticket, now) - workerTicketRank(previous, now) ||
      (previous.assignment_id ?? '').localeCompare(ticket.assignment_id ?? '', undefined, { numeric: true });
    if (order < 0) best.set(key, ticket);
  }
  return [...best.values()];
}

/** Group authoritative work without treating a reservation or tentative plan as a live claim. */
export function workerGroups(worker: WorkerRow, now = Date.now() / 1000, details?: WorkerTicketDetails): WorkerGroup[] {
  const groups = new Map<WorkerGroupKind, WorkerGroup>();
  const labels: Record<WorkerGroupKind, string> = {
    integrating: 'Integrating',
    waiting: 'Waiting to integrate',
    'remote-ci': 'Remote CI',
    offered: 'Offered',
    working: 'Working on',
    assigned: 'Assigned',
    handoff: 'Handed off',
    unresolved: 'Unresolved',
    planned: 'Planned next',
  };
  const add = (kind: WorkerGroupKind, item: WorkerGroup['tickets'][number]) => {
    const group = groups.get(kind) ?? { kind, label: labels[kind], tickets: [] };
    group.tickets.push(item);
    groups.set(kind, group);
  };
  for (const ticket of representativeWorkerTickets(worker.tickets, now)) {
    // HS2-D5KXBA: assignment history is not ticket status. The source-qualified detail wins.
    // HS2-59B0Z3: a closed code handoff can still await default-branch or gate evidence.
    if (!ticket.awaiting_shipping && details && details[qualifiedWorkerTicket(ticket.ticket)]?.status !== 'started')
      continue;
    const phase = ticket.assignment_phase;
    const kind: WorkerGroupKind =
      worker.availability !== 'live'
        ? 'unresolved'
        : phase === 'ci'
          ? 'remote-ci'
          : ticket.awaiting_shipping
            ? 'waiting'
            : phase === 'integrating' || phase === 'suspended_integration'
              ? worker.role === 'integrator'
                ? 'integrating'
                : phase === 'integrating'
                  ? 'unresolved'
                  : 'waiting'
              : worker.role === 'integrator' && (phase === 'handoff' || phase === 'verifying')
                ? 'waiting'
                : phase === 'handoff' || phase === 'verifying'
                  ? 'handoff'
                  : ticket.claim_expires_at !== null && ticket.claim_expires_at > now
                    ? 'working'
                    : phase === 'offered'
                      ? 'offered'
                      : 'assigned';
    add(kind, { ref: ticket.ticket, slug: ticket.slug ?? ticket.ticket.native_id, assignment: ticket });
  }
  const assigned = new Set(worker.tickets.map((ticket) => qualifiedWorkerTicket(ticket.ticket)));
  for (const plan of worker.planned)
    if (
      !assigned.has(qualifiedWorkerTicket(plan.entry.ticket)) &&
      (!details || details[qualifiedWorkerTicket(plan.entry.ticket)]?.status === 'started')
    )
      add('planned', { ref: plan.entry.ticket, slug: plan.entry.slug, plan });
  const order: WorkerGroupKind[] =
    worker.role === 'integrator'
      ? ['integrating', 'waiting', 'remote-ci', 'offered', 'working', 'assigned', 'handoff', 'unresolved', 'planned']
      : ['offered', 'working', 'assigned', 'handoff', 'waiting', 'remote-ci', 'unresolved', 'planned'];
  return order.flatMap((kind) => groups.get(kind) ?? []);
}

export type WorkerTicketDetails = Record<string, TicketRow | undefined>;

/**
 * Keep only the tickets an active Workers search matched, by source-qualified id (HS2-N7T4HV), and
 * drop groups left empty, so each group's count is its matches. A ticket whose details are not
 * loaded cannot match a field query, so a search hides it.
 */
export function filterWorkerGroups(groups: readonly WorkerGroup[], matches: ReadonlySet<string>): WorkerGroup[] {
  return groups.flatMap((group) => {
    const tickets = group.tickets.filter((item) => matches.has(qualifiedWorkerTicket(item.ref)));
    return tickets.length ? [{ ...group, tickets }] : [];
  });
}

/**
 * Order the tickets inside each worker group by the Workers sort (HS2-YCYXQ3). Group and column
 * order stay fixed. Planned next keeps its plan order: it is the tentative dispatch order, and a
 * re-sort would misstate what dispatch takes next. Tickets without details keep their relative
 * order after the sorted ones.
 */
export function sortWorkerGroups(
  groups: readonly WorkerGroup[],
  details: WorkerTicketDetails,
  sort: WorkspaceSort,
  direction: WorkspaceSortDirection,
): WorkerGroup[] {
  return groups.map((group) => {
    if (group.kind === 'planned') return group;
    const known = group.tickets.flatMap((item) => {
        const detail = details[qualifiedWorkerTicket(item.ref)];
        return detail ? [{ item, detail }] : [];
      }),
      unknown = group.tickets.filter((item) => !details[qualifiedWorkerTicket(item.ref)]);
    known.sort((left, right) => compareWorkspaceTickets(left.detail, right.detail, sort, direction));
    return { ...group, tickets: [...known.map(({ item }) => item), ...unknown] };
  });
}

/** A ticket source the Workers view knows about, from the project's provider descriptors. */
export interface WorkerCoverageSource extends NativeStoreSource {
  connectionId: string;
  name: string;
}

/** A Git source whose worker view could not be loaded. */
export interface WorkerSourceError {
  connectionId: string;
  name: string;
  message: string;
}

/** One source in the Workers coverage summary, listed once by its human-readable name. */
export interface WorkerCoverageItem {
  connectionId: string;
  name: string;
  reason: WorkerCoverageReason | 'load_failed';
  message?: string;
}

export interface WorkerCoverage {
  /** Failed reads and failed loads: they may recover and deserve attention. */
  problems: WorkerCoverageItem[];
  /** Unsupported by design or not observed by this pool: expected, not alarming. */
  notes: WorkerCoverageItem[];
  /** The project's ticket sources are not loaded, so coverage cannot be judged. */
  sourcesUnknown: boolean;
  /** A view reported live connection observation as unknown. */
  connectionUnknown: boolean;
}

const COVERAGE_RANK: Record<WorkerCoverageItem['reason'], number> = {
  load_failed: 0,
  failed_read: 1,
  unobserved: 2,
  unsupported: 3,
};

/**
 * HS2-7WE7CQ: one entry per uncovered ticket source, by connection id and human-readable name. It
 * merges every view's `coverage_gaps`, the project's non-Git sources (known before any view loads)
 * and failed view loads; the most serious reason wins. An older server without `coverage_gaps`
 * falls back to `uncovered_sources`, so coverage is never shown as complete when it is not.
 */
export function workerCoverage(
  views: readonly WorkerView[],
  sources: readonly WorkerCoverageSource[] | undefined,
  errors: readonly WorkerSourceError[],
): WorkerCoverage {
  const byId = new Map<string, WorkerCoverageItem>(),
    nameOf = (id: string) => sources?.find((source) => source.connectionId === id)?.name ?? id,
    add = (item: WorkerCoverageItem) => {
      const previous = byId.get(item.connectionId);
      if (!previous || COVERAGE_RANK[item.reason] < COVERAGE_RANK[previous.reason]) byId.set(item.connectionId, item);
    };
  // Server gaps first, so their names win over the client's at equal rank.
  for (const view of views)
    if (view.coverage_gaps)
      for (const gap of view.coverage_gaps)
        add({ connectionId: gap.connection_id, name: gap.name, reason: gap.reason });
    else
      for (const id of view.uncovered_sources)
        add({
          connectionId: id,
          name: nameOf(id),
          reason: sources?.find((source) => source.connectionId === id && !isNativeStoreSource(source))
            ? 'unsupported'
            : 'unobserved',
        });
  // Non-Git sources are known before any view loads (and when every view load fails).
  for (const source of sources ?? [])
    if (!isNativeStoreSource(source))
      add({ connectionId: source.connectionId, name: source.name, reason: 'unsupported' });
  for (const error of errors)
    add({ connectionId: error.connectionId, name: error.name, reason: 'load_failed', message: error.message });
  const items = [...byId.values()];
  return {
    problems: items.filter((item) => item.reason === 'load_failed' || item.reason === 'failed_read'),
    notes: items.filter((item) => item.reason === 'unsupported' || item.reason === 'unobserved'),
    sourcesUnknown: sources === undefined,
    connectionUnknown: views.some((view) => !view.connection_coverage),
  };
}
