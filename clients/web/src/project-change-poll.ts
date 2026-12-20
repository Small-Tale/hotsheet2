/**
 * The application side of a project's change feed: what a page of change events does to the open
 * project (refresh, barrier, per-kind handlers). The project's real-time channels feed it
 * (docs/40 §40.16–§40.19); the legacy change-stream transport that once fed it was removed with
 * HS2-S17XGB.
 */
import type { PollResponse } from './api';
import { parseRemoteProjectId } from './remote-projects/identity';

const TICKET_CHANGE_KINDS = new Set([
  'attachment_added',
  'attachment_removed',
  'assigned',
  'changed',
  'claimed',
  'closed',
  'created',
  'deleted',
  'moved',
  // HS2-T0ENZG: a provider ticket's process claim fills its row's claim fields.
  'process_claim_changed',
  'released',
  'renewed',
  'updated',
]);

export interface ProjectChangePollOptions {
  refresh(): Promise<void>;
  beforeRefresh?(): Promise<void>;
  shouldRefresh?(response: PollResponse): boolean;
  onEvents?(response: PollResponse): Promise<void>;
  /**
   * Narrow a page before anything applies it (HS2-44YMZ1): the channels drop a change another
   * channel already delivered. An overflow page is never narrowed.
   */
  filterEvents?(response: PollResponse): PollResponse;
  /**
   * Continuity was (re)established without a replayable gap: the first handshake, a fresh
   * handshake after an outage, or an overflowed replay. Event-driven state that is not
   * ticket rows (pending permissions, drive connections) reconciles here instead of on a
   * timer (HS2-NKCXW4). Never called for a failed request, so an error cannot loop it. `cursor` is
   * the replay position continuity was established at (HS2-SQKJYG).
   */
  onResync?(reason: ProjectChangeResync, cursor: number): Promise<void> | void;
  onError?(reason: unknown): void;
}

/** Why a change stream asked its owner to reconcile event-driven state. */
export type ProjectChangeResync = 'initial' | 'reconnect' | 'overflow';

export const containsTicketChange = (response: PollResponse): boolean =>
  response.overflow || response.events.some((event) => TICKET_CHANGE_KINDS.has(event.kind));

export const containsRepositoryChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some((event) => event.kind === 'repository_changed' && event.id === checkoutId);

/** A background sync raised one of this checkout's ticket stores across a GitHub size limit (HS2-KKFEY5). */
export const containsRepositorySizeChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some((event) => event.kind === 'repository_size' && event.id === checkoutId);

/** A sync changed the health state of one of this checkout's ticket stores (HS2-ADHFKZ). */
export const containsTicketStoreSyncChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some((event) => event.kind === 'ticket_store_sync' && event.id === checkoutId);

/**
 * The project's orchestration settings changed, or a session an orchestrator started changed
 * (HS2-W27N1D). Session events are tagged with the hosting checkout, so any one is enough to read the
 * project's sessions again.
 */
export const containsOrchestrationChange = (response: PollResponse, checkoutId: string): boolean =>
  response.overflow ||
  response.events.some(
    (event) =>
      (event.kind === 'orchestration_changed' && event.id === checkoutId) || event.kind === 'orchestration_session',
  );

/** The publication state of this checkout's group registry changed (HS2-1CWD0H), or its entries did
 * (a rename or a pulled group, HS2-70JS8B): either way the group list is reread. */
export const containsGroupRegistrySyncChange = (response: PollResponse, checkoutId: string): boolean =>
  response.events.some(
    (event) =>
      (event.kind === 'group_registry_sync' || event.kind === 'group_registry_changed') && event.id === checkoutId,
  );

/** The checkout's milestone registry or effective time zone changed (HS2-S39PG2). */
export function containsMilestonesChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'milestones_changed' && event.id === checkoutId);
}

/** The checkout's automation rules or Group new tickets switch changed (HS2-PV2F9H). */
export function containsAutomationChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'automation_changed' && event.id === checkoutId);
}

/** A local orchestration gate changed the checkout's milestone risk (HS2-FVRRQ4). */
export function containsMilestoneRiskChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'milestone_risk_changed' && event.id === checkoutId);
}

/** A publication status changed for this checkout's milestone registry (HS2-BXKWB4). */
export function containsMilestoneRegistrySyncChange(response: PollResponse, projectId: string): boolean {
  const checkoutId = parseRemoteProjectId(projectId)?.checkoutId ?? projectId;
  return response.events.some((event) => event.kind === 'milestone_registry_sync' && event.id === checkoutId);
}

const wasAborted = (signal: AbortSignal): boolean => signal.aborted;

const resync = async (options: ProjectChangePollOptions, reason: ProjectChangeResync, cursor: number) => {
  try {
    await options.onResync?.(reason, cursor);
  } catch (error) {
    options.onError?.(error);
  }
};

/**
 * Where a change feed hands what it read (HS2-SH9179). Each call is awaited before the feed hands
 * over more, so a sink controls back-pressure and per-project ordering.
 */
export interface ProjectChangeSink {
  /** Continuity was (re)established; `cursor` is the replay position at that moment. */
  resync(reason: ProjectChangeResync, cursor: number, epoch?: string): Promise<void>;
  /** A replayed or live page; `forceRefresh` reconciles ticket state even without ticket events. */
  deliver(response: PollResponse, forceRefresh: boolean): Promise<void>;
}

/**
 * Turns a change feed's output into resync, event, barrier,
 * and refresh calls in the same order the original single-function stream made them.
 */
export function createProjectChangeConsumer(options: ProjectChangePollOptions, signal: AbortSignal): ProjectChangeSink {
  return {
    resync: (reason, cursor) => resync(options, reason, cursor),
    deliver: async (page, forceRefresh) => {
      if (wasAborted(signal)) return;
      const response = page.overflow || !options.filterEvents ? page : options.filterEvents(page);
      if (response.overflow) await resync(options, 'overflow', response.cursor);
      if (wasAborted(signal)) return;
      if (response.events.length && options.onEvents)
        await options.onEvents(response).catch((reason: unknown) => {
          options.onError?.(reason);
        });
      const candidate = forceRefresh || containsTicketChange(response);
      if (!candidate) return;
      await options.beforeRefresh?.().catch((reason: unknown) => {
        options.onError?.(reason);
      });
      if (wasAborted(signal)) return;
      const reconcile = forceRefresh || (options.shouldRefresh?.(response) ?? containsTicketChange(response));
      if (reconcile)
        await options.refresh().catch((reason: unknown) => {
          options.onError?.(reason);
        });
    },
  };
}
