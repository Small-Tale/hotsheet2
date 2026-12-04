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
