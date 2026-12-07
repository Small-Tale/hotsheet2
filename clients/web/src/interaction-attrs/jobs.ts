import { action } from 'kerfjs/actions';

export const JOB_ACTIONS = {
  toggle: action('toggle-job'),
  cancel: action('cancel-job'),
  dismiss: action('dismiss-job'),
  open: action('open-job-url'),
} as const;

export const TICKET_JOBS_LINK_ACTION = action('show-ticket-jobs');

/** HS2-JYXWZ1: the Output disclosure's native `toggle` (it does not bubble: capture it). */
export const JOB_OUTPUT_ACTION = action('toggle-job-output');

/** HS2-DYQ20F: reread a project's Jobs after a failed read. */
export const JOBS_RETRY_ACTION = action('retry-jobs');
