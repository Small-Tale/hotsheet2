import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

export const ATTACHMENT_REPAIR_ACTIONS = {
  open: action('open-attachment-repair'),
  close: action('close-attachment-repair'),
  submit: action('submit-attachment-repair'),
} as const;

export const ATTACHMENT_REPAIR_DIALOG = attr('data-dialog-component', 'attachment-repair-dialog');

export const ATTACHMENT_REPAIR_SOURCE = attr('data-attachment-repair-source', 'true');
