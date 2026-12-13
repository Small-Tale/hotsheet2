import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: workspace search, sort, and the quick ticket composer.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/search-and-composer.ts` register `.selector`.
 */
export const SEARCH_AND_COMPOSER_ACTIONS = {
  expandTicketComposer: action('expand-ticket-composer'),
  /** Minimize the open composer into the Minimized control, keeping its draft (HS2-3JR0ZH). */
  minimizeTicketComposer: action('minimize-ticket-composer'),
  /** The destination toggle: Up Next or Backlog, whichever it shows (HS2-SMH0K5). */
  toggleNewTicketDestination: action('toggle-new-ticket-destination'),
  toggleNewTicketDestinationOptions: action('toggle-new-ticket-destination-options'),
  /** A destination menu choice; the item's `value` is `up-next` or `backlog` (HS2-SMH0K5). */
  chooseNewTicketDestination: action('choose-new-ticket-destination'),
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
  /** The composer's Kerf DialogSurface, which protects its own `data-component` (HS2-CR912H). */
  quickTicketComposer: attr('data-dialog-component', 'quick-ticket-composer'),
  newTicketDestinationMenu: attr('data-new-ticket-destination-menu', 'true'),
  newTicketTitleField: attr('name', 'new-ticket-title'),
  newTicketDetailsField: attr('name', 'new-ticket-details'),
  newTicketCategoryField: attr('name', 'new-ticket-category'),
  newTicketPriorityField: attr('name', 'new-ticket-priority'),
  newTicketMilestoneField: attr('name', 'new-ticket-milestone'),
  newTicketSourceField: attr('name', 'new-ticket-source'),
  newTicketDropTarget: attr('data-new-ticket-drop-target', 'true'),
  newTicketAttachmentsField: attr('name', 'new-ticket-attachments'),
} as const;
