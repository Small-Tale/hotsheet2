import type { NotificationChannel, NotificationConfig, NotificationRule } from './api';

/** The settings page id App Settings › Notifications' selection is kept under (HS2-Q10YY2). */
export const NOTIFICATION_SETTINGS_PAGE = 'notifications';

/** A channel row's selection id; channel and rule ids may repeat, so each kind has a prefix. */
export const channelItemId = (id: string): string => `channel:${id}`;
/** A rule row's selection id. */
export const ruleItemId = (id: string): string => `rule:${id}`;

/** Selectable ids in display order (HS2-Q10YY2): channels, then rules, so a Shift range runs across both. */
export function notificationItemIds(config: NotificationConfig | undefined): readonly string[] {
  if (!config) return [];
  return [
    ...config.channels.map((channel) => channelItemId(channel.id)),
    ...config.rules.map((rule) => ruleItemId(rule.id)),
  ];
}

/** The selected channels and rules, in display order; ids no longer listed drop out. */
export interface NotificationSelected {
  readonly channels: readonly NotificationChannel[];
  readonly rules: readonly NotificationRule[];
  readonly count: number;
}

export function notificationSelected(
  config: NotificationConfig | undefined,
  ids: readonly string[],
): NotificationSelected {
  const chosen = new Set(ids),
    channels = (config?.channels ?? []).filter((channel) => chosen.has(channelItemId(channel.id))),
    rules = (config?.rules ?? []).filter((rule) => chosen.has(ruleItemId(rule.id)));
  return { channels, rules, count: channels.length + rules.length };
}

/** The channel or rule a selection id names, for double-click to open its editor. */
export function notificationItemOf(id: string): { kind: 'channel' | 'rule'; id: string } | undefined {
  if (id.startsWith('channel:')) return { kind: 'channel', id: id.slice('channel:'.length) };
  if (id.startsWith('rule:')) return { kind: 'rule', id: id.slice('rule:'.length) };
  return undefined;
}
