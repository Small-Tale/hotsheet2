import { action } from 'kerfjs/actions';

export const JOB_ACTIONS = {
  /** HS2-XNTFMT: select the Job, as a ticket row is selected; its details open in the inspector. */
  select: action('select-job'),
  /** HS2-4VK4BN: expand a ticket's linked Job row in place. */
  toggle: action('toggle-job'),
  cancel: action('cancel-job'),
  /** HS2-R31A38: stop watching a watch Job, leaving its CI run or other operation alone. */
  stopWatching: action('stop-watching-job'),
  dismiss: action('dismiss-job'),
  open: action('open-job-url'),
} as const;

export const TICKET_JOBS_LINK_ACTION = action('show-ticket-jobs');

/** HS2-JYXWZ1: the Output disclosure's native `toggle` (it does not bubble: capture it). */
export const JOB_OUTPUT_ACTION = action('toggle-job-output');

/** HS2-DYQ20F: reread a project's Jobs after a failed read. */
export const JOBS_RETRY_ACTION = action('retry-jobs');
