import { action } from 'kerfjs/actions';

export const JOB_ACTIONS = {
  toggle: action('toggle-job'),
  cancel: action('cancel-job'),
  dismiss: action('dismiss-job'),
  open: action('open-job-url'),
} as const;

export const TICKET_JOBS_LINK_ACTION = action('show-ticket-jobs');
