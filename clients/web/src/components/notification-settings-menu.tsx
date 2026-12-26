import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Pencil, Power, PowerOff, Send, ShieldCheck, Trash2 } from 'lucide';

import type { NotificationChannel, NotificationRule } from '../api';
import { contextMenuAnchor } from '../context-menu-position';
import { NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS } from '../interaction-attrs/notifications-and-links';
import { eventLabel } from '../notification-settings-model';
import type { NotificationSelected } from '../notification-settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

const ids = (values: readonly string[]) => JSON.stringify(values);
const plural = (count: number, one: string, many: string) => `${String(count)} ${count === 1 ? one : many}`;
const divider = { kind: 'divider' as const };
const removeIcon = <LucideIcon icon={Trash2} name="trash-2" color={uiColor('danger-on-quiet')} />;

/** A channel's name as its row shows it. */
export const channelName = (channel: NotificationChannel): string => channel.label ?? channel.id;
/** A rule's name as its row shows it: its events. */
export const ruleName = (rule: NotificationRule): string => rule.events.map(eventLabel).join(', ');

/** One channel's commands, as its row "…" held them (HS2-DPBJJA). */
function channelItems(channel: NotificationChannel, external: boolean): PopupMenuEntry[] {
  const attributes = { 'data-channel-ids': ids([channel.id]) };
  return [
    {
      label: 'Send Test',
      action: ACTIONS.testNotificationChannel.value,
      icon: <LucideIcon icon={Send} name="send" />,
      attributes,
    },
    {
      label: 'Edit…',
      action: ACTIONS.editNotificationChannel.value,
      icon: <LucideIcon icon={Pencil} name="pencil" />,
      attributes,
    },
    {
      label: channel.enabled ? 'Disable' : 'Enable',
      action: ACTIONS.toggleNotificationChannel.value,
      icon: channel.enabled ? (
        <LucideIcon icon={PowerOff} name="power-off" />
      ) : (
        <LucideIcon icon={Power} name="power" />
      ),
      attributes: { ...attributes, 'data-enabled': String(!channel.enabled) },
    },
    ...(external
      ? [
          {
            label: 'Approve Plugin',
            action: ACTIONS.trustNotificationChannel.value,
            icon: <LucideIcon icon={ShieldCheck} name="shield-check" />,
            attributes,
          },
        ]
      : []),
    divider,
    { label: 'Remove', action: ACTIONS.removeNotificationChannel.value, tone: 'danger', icon: removeIcon, attributes },
  ];
}

/** One rule's commands. */
function ruleItems(rule: NotificationRule): PopupMenuEntry[] {
  const attributes = { 'data-rule-ids': ids([rule.id]) };
  return [
    {
      label: 'Edit…',
      action: ACTIONS.editNotificationRule.value,
      icon: <LucideIcon icon={Pencil} name="pencil" />,
      attributes,
    },
    { label: 'Remove', action: ACTIONS.removeNotificationRule.value, tone: 'danger', icon: removeIcon, attributes },
  ];
}

/**
 * Several selected rows (HS2-Q10YY2): channels get Send Tests, Enable or Disable for those it changes,
 * and Remove; rules get Remove. Edit… and Approve Plugin act on one row at a time.
 */
function batchItems({ channels, rules }: NotificationSelected): PopupMenuEntry[] {
  const groups: PopupMenuEntry[][] = [];
  if (channels.length > 0) {
    const all = channels.map((channel) => channel.id),
      disabled = channels.filter((channel) => !channel.enabled).map((channel) => channel.id),
      enabled = channels.filter((channel) => channel.enabled).map((channel) => channel.id),
      noun = (count: number) => plural(count, 'Channel', 'Channels');
    groups.push([
      {
        label: `Send ${plural(all.length, 'Test', 'Tests')}`,
        action: ACTIONS.testNotificationChannel.value,
        icon: <LucideIcon icon={Send} name="send" />,
        attributes: { 'data-channel-ids': ids(all) },
      },
      ...(disabled.length > 0
        ? [
            {
              label: `Enable ${noun(disabled.length)}`,
              action: ACTIONS.toggleNotificationChannel.value,
              icon: <LucideIcon icon={Power} name="power" />,
              attributes: { 'data-channel-ids': ids(disabled), 'data-enabled': 'true' },
            },
          ]
        : []),
      ...(enabled.length > 0
        ? [
            {
              label: `Disable ${noun(enabled.length)}`,
              action: ACTIONS.toggleNotificationChannel.value,
              icon: <LucideIcon icon={PowerOff} name="power-off" />,
              attributes: { 'data-channel-ids': ids(enabled), 'data-enabled': 'false' },
            },
          ]
        : []),
      {
        label: `Remove ${noun(all.length)}`,
        action: ACTIONS.removeNotificationChannel.value,
        tone: 'danger',
        icon: removeIcon,
        attributes: { 'data-channel-ids': ids(all) },
      },
    ]);
  }
  if (rules.length > 0)
    groups.push([
      {
        label: `Remove ${plural(rules.length, 'Rule', 'Rules')}`,
        action: ACTIONS.removeNotificationRule.value,
        tone: 'danger',
        icon: removeIcon,
        attributes: { 'data-rule-ids': ids(rules.map((rule) => rule.id)) },
      },
    ]);
  return groups.flatMap((group, index) => (index === 0 ? group : [divider, ...group]));
}

/**
 * The Notifications selection menu (HS2-Q10YY2), opened by right-click, the keyboard menu key, or the
 * workspace toolbar's "…". One row gets the commands its row "…" used to hold; several get batch verbs.
 */
export function NotificationSettingsMenu({
  x,
  y,
  selected,
  external,
}: {
  x: number;
  y: number;
  selected: NotificationSelected;
  /** Whether a channel's notifier is an external plugin, which offers Approve Plugin. */
  external: (channel: NotificationChannel) => boolean;
}) {
  const [channel] = selected.channels,
    [rule] = selected.rules;
  const single = selected.count === 1;
  const items = !single
    ? batchItems(selected)
    : channel
      ? channelItems(channel, external(channel))
      : rule
        ? ruleItems(rule)
        : [];
  const noun =
    selected.rules.length === 0 ? 'Channels' : selected.channels.length === 0 ? 'Rules' : 'Channels and Rules';
  const label = !single
    ? `Actions for ${String(selected.count)} Selected ${noun}`
    : `Actions for ${channel ? channelName(channel) : rule ? ruleName(rule) : ''}`;
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={label}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-notification-settings-menu': '' }}
      items={items}
    />
  );
}
