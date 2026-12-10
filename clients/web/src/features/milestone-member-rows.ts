import { signal } from 'kerfjs';

import type { MilestoneSummary, TicketRow } from '../api';

/**
 * The inspected milestone's member rows (HS2-TB9YAR), so its Blocked, At Risk and Needs Answers
 * sections render the shared ticket card from the same enriched rows the ticket list shows. The
 * roll-up's own ticket references carry only identity.
 *
 * Rows load once per registry summary: the registry refreshes the inspected summary over the
 * checkout's change stream, so each refreshed summary reloads its rows and no timer polls. A newer
 * request supersedes an older one; a refresh keeps the previous rows until its answer arrives.
 *
 * HS2-F4GWJY: while a read is in flight the rows are not settled, so the inspector keeps a signal
 * ticket without a row pending instead of painting it as an unreadable plain item that a card then
 * replaces. The rows of recently inspected milestones stay cached, so switching back shows their
 * cards at once and the fresh read reconciles them.
 */
export interface MilestoneMemberRowsState {
  projectId: string;
  milestoneId: string;
  /** Rows by `connection_id:id`. */
  rows: Readonly<Record<string, TicketRow>>;
  /** A read for this milestone is still in flight (HS2-F4GWJY). */
  loading: boolean;
}

/** How many inspected milestones keep their rows for an instant switch back (HS2-F4GWJY). */
export const MILESTONE_MEMBER_ROWS_CACHE_LIMIT = 8;

export type MilestoneMemberRowsLoader<P extends { id: string }> = (
  project: P,
  milestoneId: string,
) => Promise<readonly TicketRow[]>;

export function milestoneMemberKey(ticket: { connection_id: string; id: string }): string {
  return `${ticket.connection_id}:${ticket.id}`;
}

/**
 * HS2-9WXBGF: the rows a ticket action can act on: the ticket list's loaded rows, then any context
 * rows (the inspected milestone's members) the list has not loaded. Actions find tickets by their
 * source-qualified id (HS2-0SB96H), so a listed row wins over a context row for the same ticket, a
 * sibling source's same-slug ticket stays distinct, and the list's order is kept.
 */
export function withContextRows<T extends { qualified_id: string }>(listed: readonly T[], context: readonly T[]): T[] {
  if (context.length === 0) return [...listed];
  const keys = new Set(listed.map((row) => row.qualified_id));
  return [...listed, ...context.filter((row) => !keys.has(row.qualified_id))];
}

export function createMilestoneMemberRows<P extends { id: string }>(load: MilestoneMemberRowsLoader<P>) {
  const state = signal<MilestoneMemberRowsState | undefined>(undefined),
    // Insertion order is recency: each answer moves its milestone to the end.
    cache = new Map<string, { token: number; rows: Readonly<Record<string, TicketRow>> }>();
  let requested: MilestoneSummary | undefined,
    generation = 0;
  const cacheKey = (projectId: string, milestoneId: string) => `${projectId}\u0000${milestoneId}`;
  /** Cache an answer unless a later read of the same milestone already answered. */
  function remember(key: string, token: number, rows: Readonly<Record<string, TicketRow>>): void {
    if ((cache.get(key)?.token ?? -1) > token) return;
    cache.delete(key);
    cache.set(key, { token, rows });
    while (cache.size > MILESTONE_MEMBER_ROWS_CACHE_LIMIT) cache.delete(cache.keys().next().value!);
  }
  /** Follow the inspected milestone; `summary` is undefined when nothing is inspected. */
  function sync(project: P | undefined, summary: MilestoneSummary | undefined): void {
    const projectId = project?.id;
    if (!project || !projectId || !summary) {
      requested = undefined;
      generation += 1;
      if (state.peek()) state.value = undefined;
      return;
    }
    if (summary === requested) return;
    requested = summary;
    const token = ++generation,
      milestoneId = summary.id,
      key = cacheKey(projectId, milestoneId),
      previous = state.peek(),
      same = previous?.projectId === projectId && previous.milestoneId === milestoneId,
      // The shown rows of this milestone, else its cached rows, stay until the answer arrives.
      shown = same ? previous.rows : cache.get(key)?.rows;
    state.value = shown ? { projectId, milestoneId, rows: shown, loading: true } : undefined;
    load(project, milestoneId).then(
      (rows) => {
        const byKey: Record<string, TicketRow> = {};
        for (const row of rows) byKey[milestoneMemberKey(row)] = row;
        // A superseded answer still caches its own milestone's rows for a switch back.
        remember(key, token, byKey);
        if (token !== generation) return;
        state.value = { projectId, milestoneId, rows: byKey, loading: false };
      },
      () => {
        // A failed read keeps rows already shown for this milestone; the identity fallback covers the rest.
        if (token === generation) state.value = { projectId, milestoneId, rows: shown ?? {}, loading: false };
      },
    );
  }
  /**
   * Reread the inspected milestone's rows, keeping the shown rows until the answer arrives
   * (HS2-9WXBGF). A ticket edit that leaves the roll-up unchanged keeps the same summary, and the
   * client's own edits skip the change stream, so neither would reload the cards otherwise.
   */
  function reload(project: P | undefined): void {
    const summary = requested;
    if (!project || !summary || state.peek()?.projectId !== project.id) return;
    requested = undefined;
    sync(project, summary);
  }
  function current(projectId: string, milestoneId: string): MilestoneMemberRowsState | undefined {
    const value = state.value;
    return value?.projectId === projectId && value.milestoneId === milestoneId ? value : undefined;
  }
  function rowsFor(projectId: string, milestoneId: string): Readonly<Record<string, TicketRow>> | undefined {
    return current(projectId, milestoneId)?.rows;
  }
  /**
   * Whether the milestone's rows are final for now (HS2-F4GWJY): its read answered or failed. Until
   * then, including before `sync` has followed a new selection, a signal ticket without a row is
   * still loading rather than unreadable.
   */
  function settledFor(projectId: string, milestoneId: string): boolean {
    const value = current(projectId, milestoneId);
    return value !== undefined && !value.loading;
  }
  function reset(): void {
    sync(undefined, undefined);
    cache.clear();
  }
  return { state, sync, reload, rowsFor, settledFor, reset };
}
