import { Badge } from '@kerfjs/ui/badge';
import { rem } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';
import {
  BellRing,
  CircleCheck,
  CircleMinus,
  CircleX,
  Mail,
  MessageCircle,
  MessageSquare,
  Puzzle,
  RefreshCw,
  Smartphone,
  Volume2,
  Webhook,
} from 'lucide';

import type { NotificationChannel, NotificationConfig, NotificationDelivery, NotifierList } from '../api';
import type { ContextMenuPosition } from '../context-menu-position';
import type { ChannelEditorState, RuleEditorState, SavedViewChoice } from '../features/notification-settings';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import { eventLabel, notifierIconName, OPTIONS_FIELD, ruleSummary } from '../notification-settings-model';
import {
  channelItemId,
  NOTIFICATION_SETTINGS_PAGE,
  notificationSelected,
  ruleItemId,
} from '../notification-settings-selection';
import { NotificationChannelDialog } from './notification-channel-dialog';
import { NotificationRuleDialog } from './notification-rule-dialog';
import { channelName, NotificationSettingsMenu, ruleName } from './notification-settings-menu';
import { SettingsItemList } from './settings-item-list';

export interface NotificationSettingsProps {
  /** Installed notifiers; absent while loading. */
  notifiers?: NotifierList;
  /** Machine-wide channels and rules; absent while loading. */
  config?: NotificationConfig;
  deliveries?: readonly NotificationDelivery[];
  /** The last failure, shown until the next change. */
  message?: string;
  /** Channels with a test, toggle, trust, or removal in flight. */
  busyChannels?: readonly string[];
  channelEditor?: ChannelEditorState;
  ruleEditor?: RuleEditorState;
  /** The open projects' saved views a rule can name (HS2-DNQFB8). */
  viewChoices?: readonly SavedViewChoice[];
  /** The selected channels' and rules' selection ids (HS2-Q10YY2). */
  selectedIds?: readonly string[];
  /** The open selection menu's anchor; absent while it is closed. */
  menu?: ContextMenuPosition;
}

/** The selection attributes every channel and rule row carries (HS2-Q10YY2). */
const selectable = (id: string) => ({
  'data-settings-selectable': 'true',
  'data-settings-page': NOTIFICATION_SETTINGS_PAGE,
  'data-settings-item-id': id,
});

const ICONS = {
  'volume-2': Volume2,
  smartphone: Smartphone,
  mail: Mail,
  webhook: Webhook,
  'message-square': MessageSquare,
  'message-circle': MessageCircle,
  puzzle: Puzzle,
} as const;

const notifierIcon = (notifier: string) => {
  const name = notifierIconName(notifier) as keyof typeof ICONS;
  return <LucideIcon icon={ICONS[name]} name={name} />;
};

const ACTIONS = NOTIFICATIONS_AND_LINKS_ACTIONS;

const outcomeIcon = {
  delivered: <LucideIcon icon={CircleCheck} name="circle-check" />,
  failed: <LucideIcon icon={CircleX} name="circle-x" />,
  suppressed: <LucideIcon icon={CircleMinus} name="circle-minus" />,
} as const;

function deliveryTime(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime())
    ? at
    : date.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

/**
 * App Settings → Notifications (HS2-DPBJJA, docs/32): delivery options, channels, rules, and recent
 * deliveries. Machine-wide, so it sits with the app settings. Channels and rules are the shared
 * selectable settings list (HS2-Q10YY2, HS2-JK2XD0): click, Cmd/Ctrl-click and Shift-click select,
 * double-click edits, and no row has its own "…". Right-click, the keyboard menu key and the workspace
 * toolbar's "…" open one selection menu (`notification-settings-menu.tsx`); the toolbar's Add Channel…
 * and Add Rule… pills add. Every action is a delegated `data-action` handled in
 * `notification-settings-interactions.ts`.
 */
export function NotificationSettings({
  notifiers,
  config,
  deliveries,
  message = '',
  busyChannels = [],
  channelEditor,
  ruleEditor,
  viewChoices = [],
  selectedIds = [],
  menu,
}: NotificationSettingsProps) {
  const loading = !config || !notifiers,
    channels = config?.channels ?? [],
    rules = config?.rules ?? [],
    descriptors = notifiers?.notifiers ?? [],
    displayName = (channel: NotificationChannel) =>
      descriptors.find((item) => item.id === channel.notifier)?.display_name ?? channel.notifier,
    external = (channel: NotificationChannel) =>
      descriptors.find((item) => item.id === channel.notifier)?.source.kind === 'external',
    selected = new Set(selectedIds),
    selection = notificationSelected(config, selectedIds);
  return (
    <div data-component="notification-settings">
      <List gap="l">
        <List gap="xs">
          <Text variant="h2">Notifications</Text>
          <Text tone="quiet">
            Send Hot Sheet events to this computer’s voice, a phone, email, or team chat. These settings apply to every
            project on this machine.
          </Text>
          {notifiers?.load_errors.length ? (
            <Text tone="danger" size="compact" role="alert">
              {`Some notifier plugins could not load: ${notifiers.load_errors.join('; ')}`}
            </Text>
          ) : null}
        </List>
        <div {...ACTIONS.saveNotificationOption.attrs}>
          <Grid minColumnWidth={rem(15)} gap="m">
            <TextField
              name={OPTIONS_FIELD.linkBase}
              label="Link Origin"
              placeholder="https://hotsheet.example.net"
              hint="Links in notifications open Hot Sheet here. Use a network address to open them on a phone; empty uses this computer."
              value={config?.link_base ?? ''}
              disabled={loading}
            />
            <TextField
              name={OPTIONS_FIELD.graceSeconds}
              label="Stopped After (Seconds)"
              type="number"
              min={1}
              hint="How long a project may hold no ticket claim before it counts as stopped."
              value={String(config?.project_activity?.grace_seconds ?? 120)}
              disabled={loading}
            />
            <TextField
              name={OPTIONS_FIELD.idleMinutes}
              label="Stuck After (Minutes)"
              type="number"
              min={0}
              hint="How long claims may be held without progress; 0 turns this off."
              value={String(config?.project_activity?.idle_minutes ?? 30)}
              disabled={loading}
            />
          </Grid>
        </div>
        <List gap="xs">
          <ListHeader label="Channels" />
          {loading ? (
            <SettingsItemList>
              <ListItem label="Loading" placeholder />
            </SettingsItemList>
          ) : channels.length === 0 ? (
            <EmptyState
              title="No channels yet."
              detail="Add a channel to send notifications to speech, ntfy, email, or chat."
            />
          ) : (
            <SettingsItemList rootAttributes={{ 'data-notification-channel-list': '' }}>
              {channels.map((channel) => {
                const id = channelItemId(channel.id);
                return (
                  <ListItem
                    action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                    itemId={id}
                    label={channelName(channel)}
                    description={displayName(channel)}
                    status={
                      channel.enabled ? undefined : (
                        <Badge tone="neutral" appearance="quiet" size="compact">
                          Disabled
                        </Badge>
                      )
                    }
                    icon={notifierIcon(channel.notifier)}
                    iconTile="neutral"
                    pressed={selected.has(id)}
                    busy={busyChannels.includes(channel.id)}
                    rootAttributes={{ 'data-notification-channel': channel.id, ...selectable(id) }}
                  />
                );
              })}
            </SettingsItemList>
          )}
        </List>
        <List gap="xs">
          <ListHeader label="Rules" />
          {!loading && rules.length === 0 ? (
            <EmptyState title="No rules yet." detail="Rules choose which events go to which channels." />
          ) : rules.length === 0 ? null : (
            <SettingsItemList rootAttributes={{ 'data-notification-rule-list': '' }}>
              {rules.map((rule) => {
                const id = ruleItemId(rule.id);
                return (
                  <ListItem
                    action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                    itemId={id}
                    label={ruleName(rule)}
                    description={ruleSummary(rule, channels)}
                    icon={<LucideIcon icon={BellRing} name="bell-ring" />}
                    iconTile="neutral"
                    pressed={selected.has(id)}
                    rootAttributes={{ 'data-notification-rule': rule.id, ...selectable(id) }}
                  />
                );
              })}
            </SettingsItemList>
          )}
        </List>
        <List gap="xs">
          <ListHeader
            label="Recent Deliveries"
            action={ACTIONS.refreshNotificationDeliveries.value}
            actionLabel="Refresh"
            actionIcon={<LucideIcon icon={RefreshCw} name="refresh-cw" />}
            actionDisabled={loading}
          />
          {deliveries?.length ? (
            <ValueTable label="Recent Deliveries" density="compact" stackBelow="compact">
              {deliveries.map((delivery) => (
                <ValueTableRow
                  icon={outcomeIcon[delivery.outcome]}
                  label={`${deliveryTime(delivery.at)} · ${eventLabel(delivery.event)}`}
                  value={`${delivery.outcome.charAt(0).toUpperCase()}${delivery.outcome.slice(1)} to ${delivery.channel}${
                    delivery.ticket ? ` (${delivery.ticket})` : ''
                  }${delivery.error ? `: ${delivery.error}` : ''}`}
                />
              ))}
            </ValueTable>
          ) : (
            <Text tone="quiet" size="compact">
              {loading ? 'Loading deliveries…' : 'No deliveries yet.'}
            </Text>
          )}
        </List>
        {/* HS2-1K6122: a change's outcome is a toast; only a failure stays here as its record. Block copy
            keeps the item inset, so it starts on the heading's text edge (HS2-R9EDXN). */}
        {message ? (
          <Text tone="danger" size="compact" role="alert">
            {message}
          </Text>
        ) : null}
      </List>
      {menu && selection.count > 0 ? (
        <NotificationSettingsMenu x={menu.x} y={menu.y} selected={selection} external={external} />
      ) : (
        <></>
      )}
      {channelEditor && notifiers ? (
        <NotificationChannelDialog
          editor={channelEditor}
          notifiers={notifiers.notifiers}
          channel={channels.find((channel) => channel.id === channelEditor.id)}
        />
      ) : null}
      {ruleEditor ? (
        <NotificationRuleDialog
          editor={ruleEditor}
          channels={channels}
          viewChoices={viewChoices}
          rule={rules.find((rule) => rule.id === ruleEditor.id)}
        />
      ) : null}
    </div>
  );
}
