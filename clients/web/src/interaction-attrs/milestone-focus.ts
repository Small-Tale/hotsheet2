import { action } from 'kerfjs/actions';

/** `data-action` specs for the Columns View milestone focus strip (HS2-HC6CVE). */
export const MILESTONE_FOCUS_ACTIONS = {
  choose: action('choose-milestone-focus'),
} as const;
