import { describe, expect, it } from 'vitest';

import type { NotificationConfig, NotifierList } from '../api';
import { NotificationSettings } from './notification-settings';
import { TicketViewAction } from './ticket-view-action';

const descriptor = (id: string, kind: 'built_in' | 'external') => ({
  id,
  display_name: id === 'pager' ? 'Team Pager' : 'Speak Aloud',
  description: '',
  capabilities: {
    formats: ['plain'],
    max_title_bytes: 250,
    max_body_bytes: 400,
    attachments: { max_count: 0, max_bytes: 0, max_total_bytes: 0, images_only: false },
    priority: true,
    click_url: true,
    audio: false,
  },
  settings: [],
  source: kind === 'external' ? { kind, dir: 'notifiers/pager' } : { kind },
});
const notifiers = {
  notifiers: [descriptor('speak', 'built_in'), descriptor('pager', 'external')],
  load_errors: [],
} as unknown as NotifierList;
const config = {
  version: 1,
  channels: [
    { id: 'desk', notifier: 'speak', label: 'Desk Voice', enabled: true, settings: {} },
    { id: 'lab', notifier: 'speak', label: 'Lab Voice', enabled: false, settings: {} },
    { id: 'page', notifier: 'pager', label: 'Pager', enabled: true, settings: {} },
  ],
  rules: [
    { id: 'blocked', events: ['ticket.blocked'], channels: ['desk'] },
    { id: 'jobs', events: ['job.failed'], channels: ['page'] },
  ],
} as unknown as NotificationConfig;
const render = (props: Parameters<typeof NotificationSettings>[0]) => String(NotificationSettings(props));
const withMenu = (ids: readonly string[]) => render({ notifiers, config, selectedIds: ids, menu: { x: 0, y: 0 } });

describe('HS2-Q10YY2 selectable Notifications channels and rules', () => {
  it('renders channels and rules as selectable settings items with no row "…" or header add', () => {
    const markup = render({ notifiers, config, selectedIds: ['channel:lab', 'rule:jobs'] });
    for (const id of ['channel:desk', 'channel:lab', 'channel:page', 'rule:blocked', 'rule:jobs'])
      expect(markup, id).toContain(`data-settings-item-id="${id}"`);
    expect(markup.match(/data-settings-page="notifications"/g)).toHaveLength(5);
    expect(markup.match(/aria-pressed="true"/g)).toHaveLength(2);
    expect(markup).not.toMatch(/aria-label="Actions for /);
    expect(markup).not.toContain('Add Channel…');
    expect(markup).not.toContain('Add Rule…');
    expect(markup).not.toContain('data-notification-settings-menu');
    // Recent Deliveries keeps its Refresh header action.
    expect(markup).toContain('data-action="refresh-notification-deliveries"');
  });

  it('gives one channel or rule its former commands', () => {
    const desk = withMenu(['channel:desk']);
    expect(desk).toContain('Actions for Desk Voice');
    for (const verb of ['Send Test', 'Edit…', 'Disable', 'Remove']) expect(desk, verb).toContain(verb);
    expect(desk).not.toContain('Approve Plugin');
    expect(desk).toContain('data-channel-ids="[&quot;desk&quot;]"');
    expect(withMenu(['channel:lab'])).toContain('Enable');
    expect(withMenu(['channel:page'])).toContain('Approve Plugin');
    const rule = withMenu(['rule:blocked']);
    expect(rule).toContain('Actions for Blocked');
    expect(rule).toContain('data-rule-ids="[&quot;blocked&quot;]"');
    expect(rule).toContain('data-action="edit-notification-rule"');
  });

  it('gives several rows batch verbs per kind', () => {
    const mixed = withMenu(['channel:desk', 'channel:lab', 'rule:blocked', 'rule:jobs']);
    expect(mixed).toContain('Actions for 4 Selected Channels and Rules');
    for (const verb of ['Send 2 Tests', 'Enable 1 Channel', 'Disable 1 Channel', 'Remove 2 Channels', 'Remove 2 Rules'])
      expect(mixed, verb).toContain(verb);
    expect(mixed).not.toContain('Edit…');
    expect(mixed).not.toContain('Approve Plugin');
    expect(withMenu(['channel:desk', 'channel:page'])).not.toContain('Enable');
    expect(withMenu(['channel:desk', 'channel:page'])).toContain('Actions for 2 Selected Channels');
    expect(withMenu(['rule:blocked', 'rule:jobs'])).toContain('Actions for 2 Selected Rules');
    expect(withMenu(['channel:gone'])).not.toContain('data-notification-settings-menu');
  });

  it('renders the toolbar pills, with Add Rule… waiting for a channel', () => {
    const markup = (action: Parameters<typeof TicketViewAction>[0]['action']) => String(TicketViewAction({ action }));
    const pill = (html: string, name: string) => new RegExp(`<[^>]*data-action="${name}"[^>]*>`).exec(html)?.[0] ?? '';
    const ready = markup({ kind: 'notification-settings', ready: true, hasChannels: true });
    expect(ready).toContain('Add Channel…');
    expect(ready).toContain('Add Rule…');
    expect(pill(ready, 'add-notification-rule')).not.toMatch(/\sdisabled/);
    const empty = markup({ kind: 'notification-settings', ready: true, hasChannels: false });
    expect(pill(empty, 'add-notification-rule')).toMatch(/\sdisabled/);
    expect(pill(empty, 'add-notification-channel')).not.toMatch(/\sdisabled/);
    const loading = markup({ kind: 'notification-settings', ready: false });
    expect(pill(loading, 'add-notification-channel')).toMatch(/\sdisabled/);
    const compact = markup({ kind: 'notification-settings', size: 'compact', ready: true, hasChannels: true });
    expect(compact).toContain('Channel…');
    expect(compact).not.toContain('Add Channel…');
  });
});
