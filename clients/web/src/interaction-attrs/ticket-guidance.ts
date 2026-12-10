import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * Project Settings › Ticket guidance (HS2-6HNKGA): the heading's Add Tag Guidance…, each row and its "…"
 * menu, and the Edit/Add Guidance dialog. Rows and menu items carry `data-guidance-type` (`category` or
 * `tag`) and `data-guidance-key`.
 */
export const TICKET_GUIDANCE_ACTIONS = {
  addTagGuidance: action('add-tag-guidance'),
  editTicketGuidance: action('edit-ticket-guidance'),
  turnOffTicketGuidance: action('turn-off-ticket-guidance'),
  resetTicketGuidance: action('reset-ticket-guidance'),
  deleteTicketGuidance: action('delete-ticket-guidance'),
  submitTicketGuidance: action('submit-ticket-guidance'),
  cancelTicketGuidance: action('cancel-ticket-guidance'),
  resetTicketGuidanceFromDialog: action('reset-ticket-guidance-from-dialog'),
  retryTicketGuidance: action('retry-ticket-guidance'),
} as const;

export const TICKET_GUIDANCE_TARGETS = {
  dialog: attr('data-dialog-component', 'ticket-guidance-dialog'),
  /** The Add Tag Guidance dialog's Tag field, checked for duplicates as it changes. */
  tag: attr('name', 'ticket-guidance-tag'),
  /** The Guidance field; Add Guidance waits for text. */
  text: attr('name', 'ticket-guidance-text'),
} as const;
