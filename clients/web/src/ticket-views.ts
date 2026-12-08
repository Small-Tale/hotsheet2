import type { CheckoutTicketQuery, TicketRow } from './api';

export type BuiltInTicketView = 'all' | 'backlog' | 'archive' | 'trash' | 'errors';
export type TicketView = BuiltInTicketView | `custom:${string}`;

/**
 * The All Tickets search scope: every collection except Trash, entered from a search's floating
 * toolbar and lasting only while that search is active (HS2-4J6764). It is never a sidebar view.
 */
export const ALL_TICKETS_SCOPE = 'all-tickets';
/** What a workspace search covers: the selected view, or All Tickets. */
export type TicketScope = TicketView | typeof ALL_TICKETS_SCOPE;

export const customTicketViewId = (id: string): TicketView => `custom:${id}`;
export const customTicketViewKey = (view: TicketScope): string | undefined =>
  view.startsWith('custom:') ? view.slice('custom:'.length) : undefined;
/**
 * The sidebar views a search-bar query is counted in. Searching from Trash searches only Trash, so
 * only the Trash row carries a search-relative count; every other search counts the ordinary views
 * and never Trash (HS2-S6TXSW).
 */
export const ticketSearchCountViews = (customViewIds: readonly string[] = [], selected?: TicketScope): TicketView[] =>
  selected === 'trash' ? ['trash'] : ['all', 'backlog', 'archive', ...customViewIds.map(customTicketViewId)];

/** Whether a search from `view` may switch into All Tickets: never from Trash or Ticket errors. */
export const canSearchAllTickets = (view: TicketView): boolean => view !== 'trash' && view !== 'errors';

/** The scope a search covers: All Tickets while that mode is on, the search is active, and `view` allows it. */
export function ticketSearchScope(view: TicketView, allTickets: boolean, searching: boolean): TicketScope {
  return allTickets && searching && canSearchAllTickets(view) ? ALL_TICKETS_SCOPE : view;
}

export const canCreateTicketInView = (view: TicketView): boolean => !['archive', 'trash', 'errors'].includes(view);
export const newTicketStatusForView = (view: TicketView): 'not_started' | 'backlog' =>
  view === 'backlog' ? 'backlog' : 'not_started';
/**
 * Where a new ticket lands. The composer's Backlog destination (HS2-V72HCC, HS2-SMH0K5) starts on in
 * the Backlog view and off elsewhere; Up Next always means Not Started, so the two never combine.
 */
export const newTicketCreationPlacement = (upNext: boolean, backlog: boolean) => ({
  status: !upNext && backlog ? ('backlog' as const) : ('not_started' as const),
  up_next: upNext,
});

/** Match a built-in collection on the server before its page size is applied. */
export function ticketViewQuery(view: TicketScope): CheckoutTicketQuery {
  if (view === ALL_TICKETS_SCOPE) return { collection: 'all' };
  if (view === 'backlog') return { status: 'backlog' };
  if (view === 'archive') return { collection: 'archive' };
  if (view === 'trash') return { collection: 'trash' };
  return { collection: 'queue' };
}

export function isOpenTicket(ticket: TicketRow): boolean {
  return ['not_started', 'started'].includes(ticket.status ?? 'not_started');
}

export function isUpNextTicket(ticket: TicketRow): boolean {
  return ticket.up_next && isOpenTicket(ticket);
}

export function isArchivedTicket(ticket: TicketRow): boolean {
  return ['archive', 'moved'].includes(ticket.status ?? '');
}

/** Soft-deleted tickets live in Trash until restored or purged by retention. */
export function isTrashedTicket(ticket: TicketRow): boolean {
  return ticket.status === 'deleted';
}

export function isQueuedTicket(ticket: TicketRow): boolean {
  return ticket.status !== 'backlog' && !isArchivedTicket(ticket) && !isTrashedTicket(ticket);
}

export function ticketsForView(tickets: readonly TicketRow[], view: TicketScope): TicketRow[] {
  if (view === 'errors') return [];
  if (view === ALL_TICKETS_SCOPE) return tickets.filter((ticket) => !isTrashedTicket(ticket));
  if (view === 'archive') return tickets.filter(isArchivedTicket);
  if (view === 'trash') return tickets.filter(isTrashedTicket);
  if (view === 'backlog') return tickets.filter((ticket) => ticket.status === 'backlog');
  return tickets.filter(isQueuedTicket);
}

/**
 * Whether a freshly created ticket would appear in `view`. Custom (saved-search) views are treated
 * as possibly-hidden because their arbitrary query is evaluated server-side, so a caller can switch
 * to the Queue after creating rather than leaving the new ticket invisible (HS2-F6937Q).
 */
export function createdTicketVisibleInView(ticket: TicketRow, view: TicketView): boolean {
  if (customTicketViewKey(view)) return false;
  return ticketsForView([ticket], view).length > 0;
}

export function selectionVisibleInView(
  tickets: readonly TicketRow[],
  selectedKeys: readonly string[],
  view: TicketView,
): string[] {
  // Selection keys are source-qualified ids (HS2-0SB96H).
  const visible = new Set(ticketsForView(tickets, view).map((ticket) => ticket.qualified_id));
  return selectedKeys.filter((key) => visible.has(key));
}

export function selectionAfterTicketViewChange(
  current: TicketView,
  next: TicketView,
  selectedSlugs: readonly string[],
): string[] {
  return current === next ? [...selectedSlugs] : [];
}
