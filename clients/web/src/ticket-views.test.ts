import { describe, expect, it } from 'vitest';

import type { TicketRow } from './api';
import {
  canCreateTicketInView,
  canSearchAllTickets,
  createdTicketVisibleInView,
  customTicketViewId,
  customTicketViewKey,
  isArchivedTicket,
  isOpenTicket,
  isQueuedTicket,
  isTrashedTicket,
  isUpNextTicket,
  newTicketCreationPlacement,
  newTicketStatusForView,
  selectionAfterTicketViewChange,
  selectionVisibleInView,
  ticketSearchCountViews,
  ticketSearchScope,
  ticketsForView,
  ticketViewQuery,
} from './ticket-views';

const ticket = (status: string): TicketRow => ({
  connection_id: 'git',
  native_id: status,
  qualified_id: `git:${status}`,
  id: status,
  slug: `HS-${status}`,
  title: status,
  status,
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
});

describe('ticket views', () => {
  it('names custom views without colliding with built-in ids', () => {
    expect(customTicketViewId('needs-docs')).toBe('custom:needs-docs');
    expect(customTicketViewKey('custom:needs-docs')).toBe('needs-docs');
    expect(customTicketViewKey('all')).toBeUndefined();
  });
  it('partitions active queue, backlog, archive, and trash without overlap', () => {
    const tickets = ['not_started', 'started', 'backlog', 'completed', 'verified', 'archive', 'deleted', 'moved'].map(
      ticket,
    );
    expect(tickets.filter(isQueuedTicket).map((item) => item.status)).toEqual([
      'not_started',
      'started',
      'completed',
      'verified',
    ]);
    expect(tickets.filter(isArchivedTicket).map((item) => item.status)).toEqual(['archive', 'moved']);
    expect(tickets.filter(isTrashedTicket).map((item) => item.status)).toEqual(['deleted']);
    expect(ticketsForView(tickets, 'all').map((item) => item.status)).toEqual([
      'not_started',
      'started',
      'completed',
      'verified',
    ]);
    expect(ticketsForView(tickets, 'backlog').map((item) => item.status)).toEqual(['backlog']);
    expect(ticketsForView(tickets, 'archive').map((item) => item.status)).toEqual(['archive', 'moved']);
    expect(ticketsForView(tickets, 'trash').map((item) => item.status)).toEqual(['deleted']);
    expect(ticketsForView(tickets, 'errors')).toEqual([]);
    const partitions = (['all', 'backlog', 'archive', 'trash'] as const).flatMap((view) =>
      ticketsForView(tickets, view),
    );
    expect(partitions).toHaveLength(tickets.length);
    expect(new Set(partitions).size).toBe(tickets.length);
    expect(canCreateTicketInView('trash')).toBe(false);
  });

  it('scopes each built-in collection before server pagination', () => {
    expect(ticketViewQuery('all')).toEqual({ collection: 'queue' });
    expect(ticketViewQuery('backlog')).toEqual({ status: 'backlog' });
    expect(ticketViewQuery('archive')).toEqual({ collection: 'archive' });
  });

  it('derives live search counts for active collections and custom views, and a Trash search counts only Trash', () => {
    expect(ticketSearchCountViews(['needs-docs'])).toEqual(['all', 'backlog', 'archive', 'custom:needs-docs']);
    expect(ticketSearchCountViews()).not.toContain('trash');
    expect(ticketSearchCountViews(['needs-docs'], 'backlog')).toEqual([
      'all',
      'backlog',
      'archive',
      'custom:needs-docs',
    ]);
    // Searching from Trash searches only Trash (HS2-S6TXSW).
    expect(ticketSearchCountViews(['needs-docs'], 'trash')).toEqual(['trash']);
  });

  it('scopes an All Tickets search to every collection except Trash, only while searching (HS2-4J6764)', () => {
    expect(ticketViewQuery('all-tickets')).toEqual({ collection: 'all' });
    expect(
      ticketsForView(['backlog', 'started', 'archive', 'deleted'].map(ticket), 'all-tickets').map((t) => t.status),
    ).toEqual(['backlog', 'started', 'archive']);
    expect(ticketSearchCountViews(['mine'], 'all-tickets')).toEqual(['all', 'backlog', 'archive', 'custom:mine']);
    expect(canSearchAllTickets('all')).toBe(true);
    expect(canSearchAllTickets('custom:mine')).toBe(true);
    expect(canSearchAllTickets('trash')).toBe(false);
    expect(canSearchAllTickets('errors')).toBe(false);
    // The scope widens only for an active search in a view that allows it.
    expect(ticketSearchScope('backlog', true, true)).toBe('all-tickets');
    expect(ticketSearchScope('backlog', true, false)).toBe('backlog');
    expect(ticketSearchScope('backlog', false, true)).toBe('backlog');
    expect(ticketSearchScope('trash', true, true)).toBe('trash');
  });

  it('creates into the visible active destination and disables creation for Archive', () => {
    expect(newTicketStatusForView('all')).toBe('not_started');
    expect(newTicketStatusForView('backlog')).toBe('backlog');
    // The composer.s Backlog destination decides the status; Up Next wins over it (HS2-V72HCC, HS2-SMH0K5).
    expect(newTicketCreationPlacement(false, false)).toEqual({ status: 'not_started', up_next: false });
    expect(newTicketCreationPlacement(false, true)).toEqual({ status: 'backlog', up_next: false });
    expect(newTicketCreationPlacement(true, false)).toEqual({ status: 'not_started', up_next: true });
    expect(newTicketCreationPlacement(true, true)).toEqual({ status: 'not_started', up_next: true });
    expect(canCreateTicketInView('all')).toBe(true);
    expect(canCreateTicketInView('backlog')).toBe(true);
    expect(canCreateTicketInView('archive')).toBe(false);
    expect(canCreateTicketInView('errors')).toBe(false);
  });

  it('reports whether a freshly created ticket is visible in the active view (HS2-F6937Q)', () => {
    // A not_started (Up Next) ticket shows in Queue but not in Backlog, so a Backlog+Up Next create must switch views.
    expect(createdTicketVisibleInView(ticket('not_started'), 'all')).toBe(true);
    expect(createdTicketVisibleInView(ticket('not_started'), 'backlog')).toBe(false);
    expect(createdTicketVisibleInView(ticket('backlog'), 'backlog')).toBe(true);
    // Archive/Trash never show a fresh not_started ticket; custom views are treated as possibly-hidden.
    expect(createdTicketVisibleInView(ticket('not_started'), 'archive')).toBe(false);
    expect(createdTicketVisibleInView(ticket('not_started'), customTicketViewId('needs-docs'))).toBe(false);
  });

  it('derives open and Up Next summary counts from workflow semantics', () => {
    const tickets = ['not_started', 'started', 'backlog', 'completed', 'verified', 'archive', 'deleted', 'moved'].map(
      (status, index) => ({ ...ticket(status), up_next: index !== 1 }),
    );
    expect(tickets.filter(isOpenTicket).map((item) => item.status)).toEqual(['not_started', 'started']);
    expect(tickets.filter(isUpNextTicket).map((item) => item.status)).toEqual(['not_started']);
  });

  it('drops selections whose status moves them outside the active view', () => {
    const tickets = [ticket('not_started'), ticket('archive'), ticket('backlog')];
    expect(
      selectionVisibleInView(
        tickets,
        tickets.map((item) => item.qualified_id),
        'all',
      ),
    ).toEqual(['git:not_started']);
    expect(
      selectionVisibleInView(
        tickets,
        tickets.map((item) => item.qualified_id),
        'archive',
      ),
    ).toEqual(['git:archive']);
    expect(
      selectionVisibleInView(
        tickets,
        tickets.map((item) => item.qualified_id),
        'backlog',
      ),
    ).toEqual(['git:backlog']);
  });

  it('drops the complete selection only when the ticket view changes', () => {
    expect(selectionAfterTicketViewChange('all', 'backlog', ['HS-ONE', 'HS-TWO'])).toEqual([]);
    expect(selectionAfterTicketViewChange('backlog', 'archive', ['HS-BACKLOG'])).toEqual([]);
    expect(selectionAfterTicketViewChange('archive', 'errors', ['HS-ARCHIVE'])).toEqual([]);
    expect(selectionAfterTicketViewChange('all', 'all', ['HS-ONE'])).toEqual(['HS-ONE']);
  });
});
