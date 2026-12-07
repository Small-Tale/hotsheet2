import { describe, expect, it } from 'vitest';

import {
  chooseNewTicketDestination,
  newTicketDestinationActive,
  type NewTicketDestinationState,
  newTicketDestinationValue,
  shownNewTicketDestination,
  toggleNewTicketDestination,
} from './new-ticket-destination';

const off = (last: NewTicketDestinationState['last'] = 'up-next'): NewTicketDestinationState => ({
  upNext: false,
  backlog: false,
  last,
});

describe('new-ticket destination (HS2-SMH0K5)', () => {
  it('shows the destination that is on, otherwise the last one chosen', () => {
    expect(shownNewTicketDestination(off())).toBe('up-next');
    expect(shownNewTicketDestination(off('backlog'))).toBe('backlog');
    expect(shownNewTicketDestination({ upNext: true, backlog: false, last: 'backlog' })).toBe('up-next');
    expect(shownNewTicketDestination({ upNext: false, backlog: true, last: 'up-next' })).toBe('backlog');
    expect(newTicketDestinationActive(off())).toBe(false);
    expect(newTicketDestinationActive({ upNext: false, backlog: true, last: 'up-next' })).toBe(true);
  });

  it('toggles the shown destination on and off and keeps showing it', () => {
    const on = toggleNewTicketDestination(off('backlog'));
    expect(on).toEqual({ upNext: false, backlog: true, last: 'backlog' });
    expect(toggleNewTicketDestination(on)).toEqual(off('backlog'));
    expect(toggleNewTicketDestination(off())).toEqual({ upNext: true, backlog: false, last: 'up-next' });
    // A fresh Backlog-view draft starts in Backlog while the remembered choice is Up Next; turning it
    // off keeps the toggle on Backlog instead of jumping back to the star.
    expect(toggleNewTicketDestination({ upNext: false, backlog: true, last: 'up-next' })).toEqual(off('backlog'));
  });

  it('turns a chosen destination on and the other off, never both, through repeated choices', () => {
    let state = off();
    for (const choice of ['backlog', 'up-next', 'up-next', 'backlog'] as const) {
      state = chooseNewTicketDestination(choice);
      expect(state.upNext && state.backlog).toBe(false);
      expect(shownNewTicketDestination(state)).toBe(choice);
      expect(newTicketDestinationActive(state)).toBe(true);
    }
    state = toggleNewTicketDestination(state);
    expect(state).toEqual(off('backlog'));
    state = toggleNewTicketDestination(state);
    expect(state).toEqual({ upNext: false, backlog: true, last: 'backlog' });
  });

  it('parses only the two menu values', () => {
    expect(newTicketDestinationValue('up-next')).toBe('up-next');
    expect(newTicketDestinationValue('backlog')).toBe('backlog');
    expect(newTicketDestinationValue('')).toBeUndefined();
    expect(newTicketDestinationValue(undefined)).toBeUndefined();
  });
});
