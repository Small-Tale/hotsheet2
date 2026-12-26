import { describe, expect, it } from 'vitest';

import type { NotificationConfig } from './api';
import {
  channelItemId,
  NOTIFICATION_SETTINGS_PAGE,
  notificationItemIds,
  notificationItemOf,
  notificationSelected,
  ruleItemId,
} from './notification-settings-selection';
import { APP_SCOPED_SETTINGS_PAGES, SELECTABLE_SETTINGS_PAGES } from './settings-selection-state';

const config = {
  channels: [
    { id: 'voice', notifier: 'say', enabled: true, settings: {} },
    { id: 'same', notifier: 'ntfy', enabled: false, settings: {} },
  ],
  rules: [{ id: 'same', events: ['ticket.completed'], channels: ['voice'] }],
} as unknown as NotificationConfig;

describe('HS2-Q10YY2 Notifications selection model', () => {
  it('lists channels, then rules, with a prefix per kind so equal ids never collide', () => {
    expect(notificationItemIds(config)).toEqual(['channel:voice', 'channel:same', 'rule:same']);
    expect(notificationItemIds(undefined)).toEqual([]);
    expect(channelItemId('a')).toBe('channel:a');
    expect(ruleItemId('a')).toBe('rule:a');
  });

  it('splits a selection by kind and drops ids no longer listed', () => {
    const selected = notificationSelected(config, ['rule:same', 'channel:gone', 'channel:same']);
    expect(selected.channels.map((channel) => channel.id)).toEqual(['same']);
    expect(selected.rules.map((rule) => rule.id)).toEqual(['same']);
    expect(selected.count).toBe(2);
    expect(notificationSelected(undefined, ['channel:voice']).count).toBe(0);
  });

  it('names the row a selection id opens', () => {
    expect(notificationItemOf('channel:voice')).toEqual({ kind: 'channel', id: 'voice' });
    expect(notificationItemOf('rule:r:1')).toEqual({ kind: 'rule', id: 'r:1' });
    expect(notificationItemOf('voice')).toBeUndefined();
  });

  it('keeps the Notifications selection once for the app', () => {
    expect(SELECTABLE_SETTINGS_PAGES[NOTIFICATION_SETTINGS_PAGE]).toBe('Channels and Rules');
    expect(APP_SCOPED_SETTINGS_PAGES.has(NOTIFICATION_SETTINGS_PAGE)).toBe(true);
  });
});
