import { action } from 'kerfjs/actions';

export const MILESTONE_SETTINGS_ACTIONS = {
  pin: action('set-milestone-pin'),
  showOrder: action('show-milestone-order-menu'),
  move: action('move-milestone-order'),
  retry: action('retry-milestone-settings'),
} as const;

export const milestoneOrderListId = (projectKey: string) => `milestone-settings:${projectKey}`;
