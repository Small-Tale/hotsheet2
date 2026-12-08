import { action } from 'kerfjs/actions';

export const MILESTONE_SETTINGS_ACTIONS = {
  pin: action('set-milestone-pin'),
  /** Select a Settings › Milestones card for the right sidebar's inspector (HS2-0QGM8S). */
  select: action('select-settings-milestone'),
  move: action('move-milestone-order'),
  retry: action('retry-milestone-settings'),
} as const;
