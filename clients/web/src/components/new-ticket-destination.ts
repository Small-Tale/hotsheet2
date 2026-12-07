/**
 * The Create ticket dialog's destination control (HS2-SMH0K5): one icon toggle whose menu chooses
 * Up Next or Backlog. The draft still stores the two exclusive placements (`upNext`, `backlog`,
 * HS2-V72HCC); `last` is the destination the toggle shows while neither is on, remembered for the
 * page session like the source pick (HS2-NZMJBJ).
 */
export type NewTicketDestination = 'up-next' | 'backlog';

export interface NewTicketDestinationState {
  readonly upNext: boolean;
  readonly backlog: boolean;
  readonly last: NewTicketDestination;
}

/** The destination the toggle shows: the one that is on, otherwise the last one chosen. */
export function shownNewTicketDestination({ upNext, backlog, last }: NewTicketDestinationState): NewTicketDestination {
  if (backlog) return 'backlog';
  if (upNext) return 'up-next';
  return last;
}

/** Whether the shown destination is on. */
export function newTicketDestinationActive(state: NewTicketDestinationState): boolean {
  return shownNewTicketDestination(state) === 'backlog' ? state.backlog : state.upNext;
}

/** The toggle's press: flip the shown destination and never leave both on. */
export function toggleNewTicketDestination(state: NewTicketDestinationState): NewTicketDestinationState {
  const shown = shownNewTicketDestination(state),
    on = !newTicketDestinationActive(state);
  return { upNext: shown === 'up-next' && on, backlog: shown === 'backlog' && on, last: shown };
}

/** A menu choice turns that destination on and the other off. */
export function chooseNewTicketDestination(choice: NewTicketDestination): NewTicketDestinationState {
  return { upNext: choice === 'up-next', backlog: choice === 'backlog', last: choice };
}

/** Parse a menu item's value; anything else is ignored. */
export function newTicketDestinationValue(value: string | undefined): NewTicketDestination | undefined {
  return value === 'up-next' || value === 'backlog' ? value : undefined;
}
