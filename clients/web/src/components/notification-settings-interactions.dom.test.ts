import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { NotificationSettings } from '../features/notification-settings';
import { idListOf, wireNotificationSettings } from './notification-settings-interactions';

let root: HTMLElement;
beforeEach(() => {
  root = document.createElement('div');
  document.body.append(root);
});
afterEach(() => {
  document.body.replaceChildren();
});

function controller() {
  const calls: unknown[][] = [];
  const record =
    (name: string) =>
    (...args: unknown[]) => {
      calls.push([name, ...args]);
      return Promise.resolve(true);
    };
  const settings = {
    config: {
      value: {
        channels: [{ id: 'desk' }, { id: 'lab' }],
        rules: [{ id: 'blocked' }],
      },
    },
    openChannelEditor: record('openChannelEditor'),
    openRuleEditor: record('openRuleEditor'),
    testChannels: record('testChannels'),
    setChannelsEnabled: record('setChannelsEnabled'),
    trustChannel: record('trustChannel'),
    removeChannels: record('removeChannels'),
    removeRules: record('removeRules'),
  } as unknown as NotificationSettings;
  return { settings, calls };
}

const entry = (action: string, attributes = '') =>
  `<button type="button" data-action="${action}" ${attributes}>${action}</button>`;

describe('HS2-Q10YY2 App Settings → Notifications interactions', () => {
  it('runs selection menu entries for one row or several, and the toolbar pills', () => {
    const { settings, calls } = controller();
    const dispose = wireNotificationSettings(root, settings);
    root.innerHTML = [
      entry('test-notification-channel', `data-channel-ids='["desk","lab"]'`),
      entry('edit-notification-channel', `data-channel-ids='["desk"]'`),
      entry('edit-notification-channel', `data-channel-ids='["gone"]'`),
      entry('toggle-notification-channel', `data-channel-ids='["desk","gone"]' data-enabled="false"`),
      entry('toggle-notification-channel', `data-channel-ids='["lab"]'`),
      entry('trust-notification-channel', `data-channel-ids='["desk"]'`),
      entry('remove-notification-channel', `data-channel-ids='["desk","lab"]'`),
      entry('edit-notification-rule', `data-rule-ids='["blocked"]'`),
      entry('remove-notification-rule', `data-rule-ids='["blocked"]'`),
      entry('remove-notification-rule', `data-rule-ids='not json'`),
      entry('add-notification-channel'),
      entry('add-notification-rule'),
    ].join('');
    for (const button of root.querySelectorAll('button')) button.click();
    expect(calls).toEqual([
      ['testChannels', ['desk', 'lab']],
      ['openChannelEditor', 'desk'],
      ['setChannelsEnabled', ['desk'], false],
      ['trustChannel', 'desk'],
      ['removeChannels', ['desk', 'lab']],
      ['openRuleEditor', 'blocked'],
      ['removeRules', ['blocked']],
      ['openChannelEditor'],
      ['openRuleEditor'],
    ]);
    dispose();
    root.querySelector('button')?.click();
    expect(calls).toHaveLength(9);
  });

  it('reads only non-empty string ids', () => {
    const button = document.createElement('button');
    button.dataset.channelIds = JSON.stringify(['a', 1, '', 'b']);
    button.dataset.ruleIds = '{}';
    expect(idListOf(button, 'data-channel-ids')).toEqual(['a', 'b']);
    expect(idListOf(button, 'data-rule-ids')).toEqual([]);
  });
});
