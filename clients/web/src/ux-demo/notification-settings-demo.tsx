import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type {
  NotificationChannel,
  NotificationConfig,
  NotificationDelivery,
  NotifierDescriptor,
  NotifierList,
} from '../api';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { NotificationSettings, type NotificationSettingsProps } from '../components/notification-settings';
import { wireNotificationSettings } from '../components/notification-settings-interactions';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { TicketViewAction } from '../components/ticket-view-action';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { createNotificationSettings, type NotificationSettingsApi } from '../features/notification-settings';
import {
  NOTIFICATION_SETTINGS_PAGE,
  notificationItemIds,
  notificationItemOf,
} from '../notification-settings-selection';
import { EMPTY_SETTINGS_SELECTION, pruneSettingsSelection, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import type { DemoModule } from './demo-module';

const capabilities = (formats: string[], body: number): NotifierDescriptor['capabilities'] => ({
  formats,
  max_title_bytes: 250,
  max_body_bytes: body,
  attachments: { max_count: 0, max_bytes: 0, max_total_bytes: 0, images_only: false },
  priority: true,
  click_url: true,
  audio: false,
});

const NOTIFIERS: NotifierList = {
  notifiers: [
    {
      id: 'speak',
      display_name: 'Speak Aloud',
      description: 'Reads notifications aloud on this machine with its text-to-speech voice.',
      capabilities: { ...capabilities(['plain'], 400), audio: true },
      settings: [{ key: 'voice', label: 'Voice', type: 'string', required: false }],
      source: { kind: 'built_in' },
    },
    {
      id: 'ntfy',
      display_name: 'ntfy Push',
      description: 'Sends push notifications to phones and desktops subscribed to an ntfy topic.',
      capabilities: capabilities(['markdown', 'plain'], 4096),
      settings: [
        { key: 'server', label: 'Server', type: 'string', required: false, default: 'https://ntfy.sh' },
        { key: 'topic', label: 'Topic', type: 'string', required: true },
        { key: 'token', label: 'Access Token', type: 'secret', required: false },
        {
          key: 'priority',
          label: 'Priority',
          type: 'choice',
          required: false,
          choices: ['auto', 'low', 'default', 'high', 'urgent'],
          default: 'auto',
        },
        { key: 'tags', label: 'Tags', type: 'list', required: false },
      ],
      source: { kind: 'built_in' },
    },
    {
      id: 'slack',
      display_name: 'Slack',
      description: 'Posts to a Slack channel through an incoming webhook.',
      capabilities: capabilities(['markdown'], 2800),
      settings: [{ key: 'webhook_url', label: 'Incoming Webhook URL', type: 'secret', required: true }],
      source: { kind: 'built_in' },
    },
    {
      id: 'pager',
      display_name: 'Team Pager',
      description: 'An external notifier plugin installed on this machine.',
      capabilities: capabilities(['plain'], 1000),
      settings: [{ key: 'escalate', label: 'Escalate Errors', type: 'bool', required: false }],
      source: { kind: 'external', dir: 'notifiers/pager' },
    },
  ],
  load_errors: [],
};

function fixtureConfig(): NotificationConfig {
  return {
    version: 1,
    link_base: 'https://hotsheet.example.net',
    project_activity: { grace_seconds: 120, idle_minutes: 30 },
    channels: [
      {
        id: 'phone',
        notifier: 'ntfy',
        label: 'My Phone',
        enabled: true,
        settings: { topic: 'hs-7f3k', token: { secret: 'notify-phone-token' }, priority: 'auto' },
        quiet_hours: { start: '22:00', end: '07:00', time_zone: 'America/Los_Angeles', allow_errors: true },
      },
      {
        id: 'team',
        notifier: 'slack',
        label: 'Release Channel in the Platform Team Workspace',
        enabled: false,
        settings: { webhook_url: { secret: 'notify-team-webhook_url' } },
      },
      { id: 'pager', notifier: 'pager', enabled: true, settings: {}, plugin_digest: 'abc' },
    ],
    rules: [
      {
        id: 'attention',
        events: ['ticket.feedback_needed', 'permission.requested'],
        channels: ['phone'],
        enabled: true,
        filter: { min_severity: 'warning', views: [{ checkout: 'rocket-1a2b', view: 'release' }] },
        cooldown_seconds: 600,
      },
      {
        id: 'stopped',
        events: ['project.stopped'],
        channels: ['phone', 'team'],
        enabled: true,
        cooldown_seconds: 0,
      },
    ],
  };
}

const DELIVERIES: [NotificationDelivery, ...NotificationDelivery[]] = [
  {
    id: 'd3',
    at: '2026-10-29T17:42:00Z',
    event: 'project.stopped',
    channel: 'phone',
    notifier: 'ntfy',
    outcome: 'delivered',
    attempts: 1,
    truncated: false,
    omitted_attachments: 0,
  },
  {
    id: 'd2',
    at: '2026-10-29T17:10:00Z',
    event: 'ticket.feedback_needed',
    channel: 'team',
    notifier: 'slack',
    outcome: 'failed',
    attempts: 3,
    error: 'Slack is unavailable (503)',
    ticket: 'HS2-7F3K9Q',
    truncated: false,
    omitted_attachments: 0,
  },
  {
    id: 'd1',
    at: '2026-10-29T03:15:00Z',
    event: 'permission.requested',
    channel: 'phone',
    notifier: 'ntfy',
    outcome: 'suppressed',
    attempts: 0,
    error: 'quiet hours 22:00-07:00 (America/Los_Angeles)',
    truncated: false,
    omitted_attachments: 0,
  },
];

let config = fixtureConfig();

/** An in-memory server with the admin workflow's shapes, so the demo runs the real controller. */
/** Channels, rules and deliveries, static, for the SettingsWorkspace demo's Notifications category (HS2-ECXFFG). */
export function notificationSettingsWorkspaceFixture(): NotificationSettingsProps {
  return { notifiers: NOTIFIERS, config: fixtureConfig(), deliveries: DELIVERIES };
}

const demoApi: NotificationSettingsApi = {
  notifiers: () => Promise.resolve(NOTIFIERS),
  notificationConfig: () => Promise.resolve(structuredClone(config)),
  notificationDeliveries: () => Promise.resolve(DELIVERIES),
  saveNotificationChannel: (id, body) => {
    const channel: NotificationChannel = { id, ...body };
    config.channels = [...config.channels.filter((item) => item.id !== id), channel];
    return Promise.resolve(channel);
  },
  saveNotificationChannelSecret: (id, field) => {
    const channel = config.channels.find((item) => item.id === id);
    if (channel) channel.settings[field] = { secret: `notify-${id}-${field}` };
    return Promise.resolve(undefined);
  },
  removeNotificationChannel: (id) => {
    config.channels = config.channels.filter((item) => item.id !== id);
    const removed = config.rules.filter((rule) => rule.channels.every((channel) => channel === id)).map((r) => r.id);
    config.rules = config.rules
      .filter((rule) => !removed.includes(rule.id))
      .map((rule) => ({ ...rule, channels: rule.channels.filter((channel) => channel !== id) }));
    return Promise.resolve({ removed: true, removed_rules: removed, deleted_secrets: [] });
  },
  testNotificationChannel: (id) => Promise.resolve({ ...DELIVERIES[0], id: `test-${id}`, event: 'test', channel: id }),
  trustNotificationChannel: (id) => Promise.resolve(config.channels.find((item) => item.id === id)!),
  saveNotificationRule: (id, rule) => {
    config.rules = [...config.rules.filter((item) => item.id !== id), { id, ...rule }];
    return Promise.resolve({ id, ...rule });
  },
  removeNotificationRule: (id) => {
    config.rules = config.rules.filter((item) => item.id !== id);
    return Promise.resolve(undefined);
  },
  saveNotificationLinkBase: (url) => {
    config.link_base = url ?? undefined;
    return Promise.resolve(undefined);
  },
  saveNotificationProjectTiming: (timing) => {
    config.project_activity = { ...config.project_activity, ...timing };
    return Promise.resolve(config.project_activity);
  },
};

/** The production controller over the in-memory server; the dialog entries share it (HS2-3QQK5Q). */
export const notificationSettingsDemoController = createNotificationSettings({
  api: () => demoApi,
  savedViews: () =>
    Promise.resolve([
      {
        checkout: 'rocket-1a2b',
        project: 'Rocket',
        views: [
          { id: 'release', name: 'Release', query: 'tag:release' },
          { id: 'needs-docs', name: 'Needs Docs', query: 'tag:docs AND is:open' },
        ],
      },
    ]),
});

/** The Interactive example's selection and open menu (HS2-Q10YY2), over the production wiring. */
const selection = signal<SettingsSelection>(EMPTY_SETTINGS_SELECTION),
  menu = signal<TriggeredMenuState | undefined>(undefined);
const listedIds = () => notificationItemIds(notificationSettingsDemoController.config.value);

export function resetNotificationSettingsDemo() {
  config = fixtureConfig();
  selection.value = EMPTY_SETTINGS_SELECTION;
  menu.value = undefined;
  notificationSettingsDemoController.closeChannelEditor();
  notificationSettingsDemoController.closeRuleEditor();
  notificationSettingsDemoController.message.value = '';
  notificationSettingsDemoController.status.value = '';
  void notificationSettingsDemoController.refresh();
}

function liveProps() {
  return {
    notifiers: notificationSettingsDemoController.notifiers.value,
    config: notificationSettingsDemoController.config.value,
    deliveries: notificationSettingsDemoController.deliveries.value,
    message: notificationSettingsDemoController.message.value,
    busyChannels: notificationSettingsDemoController.busyChannels.value,
    channelEditor: notificationSettingsDemoController.channelEditor.value,
    ruleEditor: notificationSettingsDemoController.ruleEditor.value,
    viewChoices: notificationSettingsDemoController.viewChoices.value,
  };
}

export function NotificationSettingsDemo() {
  return (
    <>
      <CatalogExample label="Interactive">
        <List gap="m">
          {/* The workspace toolbar's Add Channel… and Add Rule… pills (HS2-Q10YY2), above the page. */}
          <TicketViewAction
            action={{
              kind: 'notification-settings',
              ready: Boolean(notificationSettingsDemoController.config.value),
              hasChannels: Boolean(notificationSettingsDemoController.config.value?.channels.length),
            }}
          />
          <NotificationSettings
            {...liveProps()}
            selectedIds={pruneSettingsSelection(selection.value, listedIds()).ids}
            menu={menu.value}
          />
        </List>
      </CatalogExample>
      <CatalogExample label="Loading">
        <NotificationSettings />
      </CatalogExample>
      <CatalogExample label="Empty">
        <NotificationSettings notifiers={NOTIFIERS} config={{ version: 1, channels: [], rules: [] }} deliveries={[]} />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders (HS2-DPBJJA): the production controller and handlers over
 * fixtures. Its wiring also drives the channel and rule dialog entries (HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: {
    'notification-settings': {
      catalogExamples: true,
      Demo: NotificationSettingsDemo,
      reset: resetNotificationSettingsDemo,
    },
  },
  wire: (root) => {
    const scope = createScope();
    void notificationSettingsDemoController.refresh();
    scope.add(wireNotificationSettings(root, notificationSettingsDemoController));
    // The production selection wiring over the demo's own selection and menu signals (HS2-Q10YY2).
    scope.add(
      wireSettingsSelection(root, {
        items: listedIds,
        selection: () => pruneSettingsSelection(selection.value, listedIds()),
        select: (_page, next) => {
          selection.value = next;
        },
        openMenu: (_page, at) => {
          menu.value = at;
          revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
        },
        currentPage: () => NOTIFICATION_SETTINGS_PAGE,
        open: (_page, id) => {
          const item = notificationItemOf(id);
          if (item?.kind === 'channel') notificationSettingsDemoController.openChannelEditor(item.id);
          else if (item) notificationSettingsDemoController.openRuleEditor(item.id);
        },
      }),
    );
    scope.add(
      wireContextMenuDismissal(root, [
        {
          surface: SETTINGS_SELECTION_MENU_SURFACE,
          isOpen: () => Boolean(menu.value),
          stateToken: () => menu.value,
          close: () => {
            menu.value = undefined;
          },
          hide: true,
        },
      ]),
    );
    return () => {
      scope.dispose();
    };
  },
};
