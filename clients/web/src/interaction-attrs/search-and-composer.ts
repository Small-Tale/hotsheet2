import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: workspace search, sort, and the quick ticket composer.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/search-and-composer.ts` register `.selector`.
 */
export const SEARCH_AND_COMPOSER_ACTIONS = {
  expandTicketComposer: action('expand-ticket-composer'),
  /** Minimize the open composer into the Minimized Tickets control, keeping its draft (HS2-3JR0ZH). */
  minimizeTicketComposer: action('minimize-ticket-composer'),
  toggleNewTicketUpNext: action('toggle-new-ticket-up-next'),
  removeNewTicketAttachment: action('remove-new-ticket-attachment'),
  clearNewTicketAttachments: action('clear-new-ticket-attachments'),
  createTicketForm: action('create-ticket-form'),
  toggleRowUpNext: action('toggle-row-up-next'),
  /** The Live section's Needs-you chip: search for the tickets waiting on you (HS2-15TCAN). */
  showNeedsYouTickets: action('show-needs-you-tickets'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * workspace search, sort, and the quick ticket composer.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const SEARCH_AND_COMPOSER_TARGETS = {
  quickTicketComposer: attr('data-component', 'quick-ticket-composer'),
  newTicketTitleField: attr('name', 'new-ticket-title'),
  newTicketDetailsField: attr('name', 'new-ticket-details'),
  newTicketCategoryField: attr('name', 'new-ticket-category'),
  newTicketPriorityField: attr('name', 'new-ticket-priority'),
  newTicketMilestoneField: attr('name', 'new-ticket-milestone'),
  newTicketBacklogField: attr('name', 'new-ticket-backlog'),
  newTicketSourceField: attr('name', 'new-ticket-source'),
  newTicketDropTarget: attr('data-new-ticket-drop-target', 'true'),
  newTicketAttachmentsField: attr('name', 'new-ticket-attachments'),
} as const;
