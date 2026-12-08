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
 */
export interface MilestoneMemberRowsState {
  projectId: string;
  milestoneId: string;
  /** Rows by `connection_id:id`. */
  rows: Readonly<Record<string, TicketRow>>;
}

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
  const state = signal<MilestoneMemberRowsState | undefined>(undefined);
  let requested: MilestoneSummary | undefined,
    generation = 0;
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
      previous = state.peek(),
      same = previous?.projectId === projectId && previous.milestoneId === milestoneId;
    if (!same && previous) state.value = undefined;
    load(project, milestoneId).then(
      (rows) => {
        if (token !== generation) return;
        const byKey: Record<string, TicketRow> = {};
        for (const row of rows) byKey[milestoneMemberKey(row)] = row;
        state.value = { projectId, milestoneId, rows: byKey };
      },
      () => {
        // A failed read keeps rows already shown for this milestone; the identity fallback covers the rest.
        if (token === generation && !same) state.value = { projectId, milestoneId, rows: {} };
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
  function rowsFor(projectId: string, milestoneId: string): Readonly<Record<string, TicketRow>> | undefined {
    const current = state.value;
    return current?.projectId === projectId && current.milestoneId === milestoneId ? current.rows : undefined;
  }
  function reset(): void {
    sync(undefined, undefined);
  }
  return { state, sync, reload, rowsFor, reset };
}
