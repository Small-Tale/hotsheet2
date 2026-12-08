import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: ticket rows, bulk actions, close, and Not Working flows.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/ticket-selection.ts` register `.selector`.
 */
export const TICKET_SELECTION_ACTIONS = {
  selectTicketRow: action('select-ticket-row'),
  selectTicketColumn: action('select-ticket-column'),
  toggleSelectedUpNext: action('toggle-selected-up-next'),
  openSelectedTicketActions: action('open-selected-ticket-actions'),
  submitBulkTag: action('submit-bulk-tag'),
  openTicketMilestone: action('open-ticket-milestone'),
  clearTicketMilestone: action('clear-ticket-milestone'),
  openTicketDueDate: action('open-ticket-due-date'),
  submitTicketSchedule: action('submit-ticket-schedule'),
  cancelTicketSchedule: action('cancel-ticket-schedule'),
  changeTicketSchedule: action('change-ticket-schedule'),
  chooseBulkTag: action('choose-bulk-tag'),
  cancelBulkTicketAction: action('cancel-bulk-ticket-action'),
  openEmptyTrash: action('open-empty-trash'),
  confirmEmptyTrash: action('confirm-empty-trash'),
  selectTicketCloseTarget: action('select-ticket-close-target'),
  clearTicketCloseTarget: action('clear-ticket-close-target'),
  submitTicketClose: action('submit-ticket-close'),
  cancelTicketClose: action('cancel-ticket-close'),
  openDuplicateTarget: action('open-duplicate-target'),
  openFollowUpTarget: action('open-follow-up-target'),
  confirmBulkDelete: action('confirm-bulk-delete'),
  removeNotWorkingAttachment: action('remove-not-working-attachment'),
  submitNotWorking: action('submit-not-working'),
  cancelNotWorking: action('cancel-not-working'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * ticket rows, bulk actions, close, and Not Working flows.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const TICKET_SELECTION_TARGETS = {
  ticketScheduleDialog: attr('data-dialog-component', 'ticket-schedule-dialog'),
  reportNotWorkingContextAction: attr('data-context-action', 'Report not working'),
  reopenTicketContextAction: attr('data-context-action', 'Reopen ticket'),
  closeTicketContextAction: attr('data-context-action', 'Close ticket'),
  ticketCloseReasonField: attr('name', 'ticket-close-reason'),
  ticketCloseTargetSearchField: attr('name', 'ticket-close-target-search'),
  ticketCloseDialog: attr('data-dialog-component', 'ticket-close-dialog'),
  notWorkingNoteField: attr('name', 'not-working-note'),
  notWorkingDropzone: attr('data-not-working-dropzone', 'true'),
  /** The Not Working report's Kerf DialogSurface, which protects its own `data-component` (HS2-9HDSJB). */
  notWorkingDialog: attr('data-dialog-component', 'not-working-dialog'),
} as const;
