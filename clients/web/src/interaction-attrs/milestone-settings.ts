import { action } from 'kerfjs/actions';

export const MILESTONE_SETTINGS_ACTIONS = {
  pin: action('set-milestone-pin'),
  /** Select a Settings › Milestones card for the right sidebar's inspector (HS2-0QGM8S). */
  select: action('select-settings-milestone'),
  move: action('move-milestone-order'),
  retry: action('retry-milestone-settings'),
  focusApply: action('apply-milestone-work-focus'),
  focusDiscard: action('discard-milestone-work-focus'),
  focusRepair: action('repair-milestone-work-focus'),
  focusRetry: action('retry-milestone-work-focus'),
} as const;
