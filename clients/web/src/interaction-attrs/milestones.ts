import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

export const MILESTONE_ACTIONS = {
  openView: action('open-milestones'),
  create: action('new-milestone'),
  select: action('select-milestone'),
  showTickets: action('show-milestone-tickets'),
  openTicket: action('open-milestone-ticket'),
  toggleClosed: action('toggle-closed-milestones'),
  refresh: action('refresh-milestones'),
  reopen: action('reopen-milestone'),
  submit: action('submit-milestone-dialog'),
  cancel: action('cancel-milestone-dialog'),
  edit: action('edit-milestone'),
  editDue: action('edit-milestone-due'),
  clearDue: action('clear-milestone-due-draft'),
  close: action('close-milestone'),
  move: action('move-milestone-tickets'),
  delete: action('delete-milestone'),
} as const;

export const MILESTONE_DIALOG_TARGET = attr('data-milestone-dialog', '');

/**
 * The inspector's signal lists, whose shared ticket cards open the linked reader rather than select
 * workspace tickets (HS2-TB9YAR); ticket collection wiring skips cards inside them.
 */
export const MILESTONE_SIGNALS_TARGET = attr('data-milestone-signals', 'true');

/** Whether an event target is a card in the milestone inspector's signal lists (HS2-TB9YAR). */
export function insideMilestoneSignals(target: EventTarget | null): boolean {
  const closest = (target as Partial<Element> | null)?.closest;
  if (typeof closest !== 'function') return false;
  const list = closest.call(target, MILESTONE_SIGNALS_TARGET.selector) as Partial<HTMLElement> | null;
  return list?.dataset?.milestoneSignals === 'true';
}
