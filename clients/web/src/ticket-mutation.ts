import type { FullTicket, TicketRow } from './api';
import type { TicketPatch } from './ticket-operations';

const projectedFields = new Set([
  'title',
  'details',
  'category',
  'priority',
  'status',
  'tags',
  'up_next',
  'blocked_by',
  'blocked_reason',
  'group',
  'milestone',
  'due_on',
]);

export function projectTicketPatch<T extends TicketRow>(ticket: T, patch: TicketPatch): T {
  const projected = Object.fromEntries(Object.entries(patch).filter(([key]) => projectedFields.has(key)));
  const updated = { ...ticket, ...projected };
  if (patch.milestone === null) delete updated.milestone;
  if (patch.due_on === null) delete updated.due_on;
  return updated;
}

export function ticketRowFromFull(previous: TicketRow, ticket: FullTicket): TicketRow {
  // Full responses omit these fields when cleared, so the previous row cannot supply them.
  const updated = { ...previous, ...ticket };
  if (ticket.milestone === undefined) delete updated.milestone;
  if (ticket.due_on === undefined) delete updated.due_on;
  return updated;
}

export interface MutationTiming {
  slug?: string;
  count?: number;
  optimistic_ms: number;
  request_ms: number;
  queue_ms?: number;
  outcome: 'committed' | 'partial' | 'rolled_back' | 'stale';
}

export function reportMutationTiming(timing: MutationTiming): void {
  document.dispatchEvent(new CustomEvent<MutationTiming>('hotsheet:mutation-timing', { detail: timing }));
}
