import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { NotificationSettings } from '../features/notification-settings';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { CHANNEL_FIELD, OPTIONS_FIELD, RULE_FIELD } from '../notification-settings-model';

type ValueControl = HTMLElement & Pick<HTMLInputElement, 'value'>;

/** The ids a selection menu entry carries in a `data-*` JSON list (HS2-Q10YY2). */
export function idListOf(target: Element, attribute: 'data-channel-ids' | 'data-rule-ids'): readonly string[] {
  const raw = target.closest(`[${attribute}]`)?.getAttribute(attribute);
  if (!raw) return [];
  try {
    const values: unknown = JSON.parse(raw);
    return Array.isArray(values)
      ? values.filter((value): value is string => typeof value === 'string' && value.length > 0)
      : [];
  } catch {
    return [];
  }
}

/**
 * Delegated handlers for App Settings → Notifications (HS2-DPBJJA): options save on change, the
 * selection menu's commands (HS2-Q10YY2) test, edit, toggle, approve, and remove one row or several,
 * the toolbar's Add Channel… and Add Rule… pills open their dialogs, and the dialogs submit explicitly.
 * Row selection and opening the menu are the shared `wireSettingsSelection`. The application and the
 * catalog demo install the same handlers over the same controller.
 */
export function wireNotificationSettings(root: HTMLElement, settings: NotificationSettings): () => void {
  const lifetime = createScope();
  // HS2-Q10YY2: selection menu entries name their channels or rules in a JSON list.
  const channelsOf = (target: Element) => idListOf(target, 'data-channel-ids');
  const rulesOf = (target: Element) => idListOf(target, 'data-rule-ids');
  /** A dialog's named controls: text values by name, a lone checkbox as a boolean, and checkbox groups listed. */
  function dialogValues(dialog: Element) {
    const values: Record<string, string | boolean> = {},
      checked: Record<string, string[]> = {};
    for (const control of dialog.querySelectorAll<ValueControl>('[name]')) {
      const name = control.getAttribute('name') ?? '';
      // A Select's own inner controls belong to it; read the Select itself.
      if (control.parentElement?.closest('kui-select')) continue;
      if (control instanceof HTMLInputElement && control.type === 'checkbox') {
        if (control.closest('fieldset')) {
          checked[name] ??= [];
          if (control.checked) checked[name].push(control.value);
        } else values[name] = control.checked;
      } else values[name] = control.value;
    }
    return { values, checked };
  }
  lifetime.add(
    delegate(root, 'change', NOTIFICATIONS_AND_LINKS_ACTIONS.saveNotificationOption.selector, (event) => {
      const control = event.target as ValueControl | null,
        name = control?.getAttribute('name');
      const option =
        name === OPTIONS_FIELD.linkBase
          ? 'link-base'
          : name === OPTIONS_FIELD.graceSeconds
            ? 'grace'
            : name === OPTIONS_FIELD.idleMinutes
              ? 'idle'
              : undefined;
      if (control && option) void settings.saveOption(option, control.value);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.addNotificationChannel.selector, () => {
      settings.openChannelEditor();
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.editNotificationChannel.selector, (_event, target) => {
      const [id] = channelsOf(target);
      if (id && settings.config.value?.channels.some((channel) => channel.id === id)) settings.openChannelEditor(id);
    }),
  );
  lifetime.add(
    delegate(root, 'change', NOTIFICATIONS_AND_LINKS_ACTIONS.chooseNotificationNotifier.selector, (_event, target) => {
      const value = target.querySelector<ValueControl>(`[name="${CHANNEL_FIELD.notifier}"]`)?.value;
      if (value) settings.chooseNotifier(value);
    }),
  );
  lifetime.add(
    delegate(
      root,
      'change',
      NOTIFICATIONS_AND_LINKS_ACTIONS.chooseNotificationChannelField.selector,
      (_event, target) => {
        const name = target.getAttribute('name'),
          { value } = target as ValueControl;
        if (name && typeof value === 'string') settings.chooseChannelField(name, value);
      },
    ),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.saveNotificationChannel.selector, (_event, target) => {
      const dialog = target.closest(NOTIFICATIONS_AND_LINKS_TARGETS.notificationChannelDialog.selector);
      if (dialog) void settings.saveChannel(dialogValues(dialog).values);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.closeNotificationChannel.selector, () => {
      settings.closeChannelEditor();
    }),
  );
  lifetime.add(
    delegateCapture(
      root,
      'kui-request-close',
      NOTIFICATIONS_AND_LINKS_TARGETS.notificationChannelDialog.selector,
      () => {
        settings.closeChannelEditor();
      },
    ),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.testNotificationChannel.selector, (_event, target) => {
      const ids = channelsOf(target);
      if (ids.length > 0) void settings.testChannels(ids);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.toggleNotificationChannel.selector, (_event, target) => {
      const known = new Set(settings.config.value?.channels.map((channel) => channel.id)),
        ids = channelsOf(target).filter((id) => known.has(id)),
        enabled = target.closest('[data-enabled]')?.getAttribute('data-enabled');
      if (ids.length > 0 && (enabled === 'true' || enabled === 'false'))
        void settings.setChannelsEnabled(ids, enabled === 'true');
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.trustNotificationChannel.selector, (_event, target) => {
      const [id] = channelsOf(target);
      if (id) void settings.trustChannel(id);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.removeNotificationChannel.selector, (_event, target) => {
      const ids = channelsOf(target);
      if (ids.length > 0) void settings.removeChannels(ids);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.addNotificationRule.selector, () => {
      settings.openRuleEditor();
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.editNotificationRule.selector, (_event, target) => {
      const [id] = rulesOf(target);
      if (id && settings.config.value?.rules.some((rule) => rule.id === id)) settings.openRuleEditor(id);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.saveNotificationRule.selector, (_event, target) => {
      const dialog = target.closest(NOTIFICATIONS_AND_LINKS_TARGETS.notificationRuleDialog.selector);
      if (!dialog) return;
      const { values, checked } = dialogValues(dialog);
      void settings.saveRule(
        values,
        checked[RULE_FIELD.events] ?? [],
        checked[RULE_FIELD.channels] ?? [],
        checked[RULE_FIELD.views],
      );
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.closeNotificationRule.selector, () => {
      settings.closeRuleEditor();
    }),
  );
  lifetime.add(
    delegateCapture(root, 'kui-request-close', NOTIFICATIONS_AND_LINKS_TARGETS.notificationRuleDialog.selector, () => {
      settings.closeRuleEditor();
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.removeNotificationRule.selector, (_event, target) => {
      const ids = rulesOf(target);
      if (ids.length > 0) void settings.removeRules(ids);
    }),
  );
  lifetime.add(
    delegate(root, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.refreshNotificationDeliveries.selector, () => {
      void settings.refresh();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
