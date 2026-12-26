import { signal } from 'kerfjs';

import type {
  CustomView,
  NotificationChannel,
  NotificationChannelRemoval,
  NotificationConfig,
  NotificationDelivery,
  NotificationProjectTiming,
  NotificationRule,
  NotifierList,
} from '../api';
import { errorText } from '../json-value';
import {
  channelDraftFromForm,
  channelIdFrom,
  type FormValues,
  RULE_FIELD,
  ruleFromForm,
  viewChoiceValue,
} from '../notification-settings-model';

/** The server calls the notification settings controller makes (HS2-DPBJJA). */
export interface NotificationSettingsApi {
  notifiers(): Promise<NotifierList>;
  notificationConfig(): Promise<NotificationConfig>;
  notificationDeliveries(limit?: number): Promise<NotificationDelivery[]>;
  saveNotificationChannel(
    id: string,
    body: Omit<NotificationChannel, 'id' | 'plugin_digest'>,
  ): Promise<NotificationChannel>;
  saveNotificationChannelSecret(id: string, field: string, value: string): Promise<unknown>;
  removeNotificationChannel(id: string): Promise<NotificationChannelRemoval>;
  testNotificationChannel(id: string): Promise<NotificationDelivery>;
  trustNotificationChannel(id: string): Promise<NotificationChannel>;
  saveNotificationRule(id: string, rule: Omit<NotificationRule, 'id'>): Promise<NotificationRule>;
  removeNotificationRule(id: string): Promise<unknown>;
  saveNotificationLinkBase(url: string | null): Promise<unknown>;
  saveNotificationProjectTiming(timing: NotificationProjectTiming): Promise<unknown>;
}

/** The open channel editor: a new channel (`id` absent) or an existing one. */
export interface ChannelEditorState {
  id?: string;
  notifier: string;
  /** Controlled select values chosen in the open dialog, by control name, kept across re-renders (HS2-NNC8BG). */
  fields?: Readonly<Record<string, string>>;
  busy: boolean;
  error?: string;
}
/** One open project's saved views, for the rule dialog's saved-view choices (HS2-DNQFB8). */
export interface ProjectSavedViews {
  checkout: string;
  project: string;
  views: readonly CustomView[];
}
/** A saved-view choice: `value` is `<checkout>/<view>`, `label` names the project and view. */
export interface SavedViewChoice {
  value: string;
  label: string;
}
export interface RuleEditorState {
  id?: string;
  busy: boolean;
  error?: string;
}

/**
 * App Settings → Notifications (HS2-DPBJJA): loads the installed notifiers, machine-wide channels and
 * rules, and recent deliveries, and runs every change through the same REST admin workflow the CLI
 * uses. A refresh happens when the category opens and after each change; nothing polls.
 */
export function createNotificationSettings(dependencies: {
  api: () => NotificationSettingsApi | undefined;
  /** Saved views of the open projects; a project that fails to answer is left out. */
  savedViews?: () => Promise<readonly ProjectSavedViews[]>;
  /** HS2-1K6122: the app's toast, which announces each change's outcome. */
  notify?: (message: string) => void;
}) {
  const notifiers = signal<NotifierList | undefined>(undefined),
    config = signal<NotificationConfig | undefined>(undefined),
    deliveries = signal<NotificationDelivery[] | undefined>(undefined),
    message = signal(''),
    status = signal(''),
    channelEditor = signal<ChannelEditorState | undefined>(undefined),
    ruleEditor = signal<RuleEditorState | undefined>(undefined),
    busyChannels = signal<readonly string[]>([]),
    viewChoices = signal<readonly SavedViewChoice[]>([]);
  let generation = 0,
    // Each open or close of a dialog starts a new session, so a save that finishes after the person
    // dismissed or replaced its dialog never closes or reopens the one now shown (HS2-YAME3D).
    channelEditorSession = 0,
    ruleEditorSession = 0;

  async function refresh() {
    const api = dependencies.api();
    if (!api) return;
    const request = ++generation;
    try {
      const [list, current, recent] = await Promise.all([
        api.notifiers(),
        api.notificationConfig(),
        api.notificationDeliveries(20),
      ]);
      if (request !== generation) return;
      notifiers.value = list;
      config.value = current;
      deliveries.value = recent;
      const projects = (await dependencies.savedViews?.().catch(() => [])) ?? [];
      if (request !== generation) return;
      viewChoices.value = projects.flatMap((project) =>
        project.views.map((view) => ({
          value: viewChoiceValue({ checkout: project.checkout, view: view.id }),
          label: `${project.project} · ${view.name}`,
        })),
      );
    } catch (reason) {
      if (request === generation) message.value = errorText(reason);
    }
  }

  /** HS2-1K6122: a change's outcome is a toast, never the inline status line; `status` keeps the record. */
  function succeeded(done: string) {
    status.value = done;
    dependencies.notify?.(done);
  }

  /** Run one change, report its failure in place, and re-read what the server stored. */
  async function change(work: (api: NotificationSettingsApi) => Promise<string | undefined>) {
    const api = dependencies.api();
    if (!api) return false;
    message.value = '';
    status.value = '';
    try {
      const done = await work(api);
      if (done) succeeded(done);
      return true;
    } catch (reason) {
      // The failure stays on the page until the next change, and is announced like a success.
      message.value = errorText(reason);
      dependencies.notify?.(message.value);
      return false;
    } finally {
      await refresh();
    }
  }

  /**
   * A save failed (HS2-YAME3D). The dialog that sent it shows the reason; when the person dismissed it
   * or opened another one while the save was in flight, the reason is announced instead, and the
   * dialog now open is left alone.
   */
  function failedEditor<T extends { busy: boolean; error?: string }>(
    open: T | undefined,
    stillOpen: boolean,
    reason: unknown,
  ): T | undefined {
    if (stillOpen && open) return { ...open, busy: false, error: errorText(reason) };
    dependencies.notify?.(errorText(reason));
    return open;
  }

  function openChannelEditor(id?: string) {
    const existing = id ? config.value?.channels.find((channel) => channel.id === id) : undefined;
    const notifier = existing?.notifier ?? notifiers.value?.notifiers[0]?.id ?? '';
    channelEditorSession += 1;
    channelEditor.value = { id: existing?.id, notifier, busy: false };
  }

  function chooseNotifier(notifier: string) {
    const editor = channelEditor.value;
    if (editor && !editor.id) channelEditor.value = { ...editor, notifier, error: undefined };
  }

  /** Remember a controlled select's choice in the open channel dialog (HS2-NNC8BG). */
  function chooseChannelField(name: string, value: string) {
    const editor = channelEditor.value;
    if (editor) channelEditor.value = { ...editor, fields: { ...editor.fields, [name]: value } };
  }

  function closeChannelEditor() {
    channelEditorSession += 1;
    channelEditor.value = undefined;
  }

  async function saveChannel(values: FormValues) {
    const editor = channelEditor.value,
      api = dependencies.api(),
      descriptor = notifiers.value?.notifiers.find((item) => item.id === editor?.notifier);
    // A second Save while the first is in flight sends nothing (HS2-YAME3D).
    if (!editor || editor.busy || !api || !descriptor) return;
    const existing = editor.id ? config.value?.channels.find((channel) => channel.id === editor.id) : undefined;
    const draft = channelDraftFromForm(descriptor, values, existing);
    if ('error' in draft) {
      channelEditor.value = { ...editor, error: draft.error };
      return;
    }
    channelEditor.value = { ...editor, busy: true, error: undefined };
    const session = channelEditorSession;
    const taken = config.value?.channels.map((channel) => channel.id) ?? [];
    const id = editor.id ?? channelIdFrom(draft.label ?? descriptor.display_name, taken);
    try {
      await api.saveNotificationChannel(id, {
        notifier: descriptor.id,
        label: draft.label,
        enabled: existing?.enabled ?? true,
        settings: draft.settings,
        quiet_hours: draft.quiet_hours,
        max_per_hour: draft.max_per_hour,
      });
      for (const [field, value] of Object.entries(draft.secrets))
        await api.saveNotificationChannelSecret(id, field, value);
      if (session === channelEditorSession) closeChannelEditor();
      succeeded(editor.id ? 'Channel saved.' : 'Channel added.');
    } catch (reason) {
      channelEditor.value = failedEditor(channelEditor.value, session === channelEditorSession, reason);
    }
    await refresh();
  }

  async function withChannel(id: string, work: (api: NotificationSettingsApi) => Promise<string | undefined>) {
    busyChannels.value = [...busyChannels.value, id];
    try {
      return await change(work);
    } finally {
      // One entry per operation: a channel with a second operation still in flight stays busy (HS2-YAME3D).
      const index = busyChannels.value.indexOf(id);
      busyChannels.value = busyChannels.value.filter((_busy, at) => at !== index);
    }
  }

  const testChannel = (id: string) =>
    withChannel(id, async (api) => {
      const record = await api.testNotificationChannel(id);
      if (record.outcome !== 'delivered') throw new Error(record.error ?? 'The test notification was not delivered.');
      return 'Test notification sent.';
    });

  const setChannelEnabled = (id: string, enabled: boolean) =>
    withChannel(id, async (api) => {
      const channel = config.value?.channels.find((item) => item.id === id);
      if (!channel) return undefined;
      await api.saveNotificationChannel(id, {
        notifier: channel.notifier,
        label: channel.label,
        enabled,
        settings: channel.settings,
        quiet_hours: channel.quiet_hours,
        max_per_hour: channel.max_per_hour,
      });
      return enabled ? 'Channel enabled.' : 'Channel disabled.';
    });

  const trustChannel = (id: string) =>
    withChannel(id, async (api) => {
      await api.trustNotificationChannel(id);
      return 'Plugin approved.';
    });

  const removeChannel = (id: string) =>
    withChannel(id, async (api) => {
      const removal = await api.removeNotificationChannel(id);
      return removal.removed_rules.length
        ? `Channel removed with ${removal.removed_rules.length === 1 ? '1 rule' : `${removal.removed_rules.length} rules`} that used only it.`
        : 'Channel removed.';
    });

  function openRuleEditor(id?: string) {
    ruleEditorSession += 1;
    ruleEditor.value = { id, busy: false };
  }

  function closeRuleEditor() {
    ruleEditorSession += 1;
    ruleEditor.value = undefined;
  }

  /** `views` is the checked saved-view values, or undefined when the dialog showed no choices. */
  async function saveRule(
    values: FormValues,
    events: readonly string[],
    channels: readonly string[],
    views?: readonly string[],
  ) {
    const editor = ruleEditor.value,
      api = dependencies.api();
    if (!editor || editor.busy || !api) return;
    const existing = editor.id ? config.value?.rules.find((item) => item.id === editor.id) : undefined;
    // HS2-HKVVQQ: saving an edit never turns a disabled rule back on.
    const rule = ruleFromForm(values, events, channels, existing?.filter, views, existing?.enabled ?? true);
    if ('error' in rule) {
      ruleEditor.value = { ...editor, error: rule.error };
      return;
    }
    ruleEditor.value = { ...editor, busy: true, error: undefined };
    const session = ruleEditorSession;
    const taken = config.value?.rules.map((item) => item.id) ?? [];
    const named = values[RULE_FIELD.label],
      label = typeof named === 'string' ? named.trim() : '';
    const id = editor.id ?? channelIdFrom(label || 'rule', taken);
    try {
      await api.saveNotificationRule(id, rule);
      if (session === ruleEditorSession) closeRuleEditor();
      succeeded(editor.id ? 'Rule saved.' : 'Rule added.');
    } catch (reason) {
      ruleEditor.value = failedEditor(ruleEditor.value, session === ruleEditorSession, reason);
    }
    await refresh();
  }

  const removeRule = (id: string) =>
    change(async (api) => {
      await api.removeNotificationRule(id);
      return 'Rule removed.';
    });

  /**
   * Run one change per selected row (HS2-Q10YY2): one at a time, so a refusal stops none of the others,
   * with each channel marked busy, then one toast and one re-read for all of them. Refusals stay on the
   * page, named, until the next change. Returns whether every row succeeded.
   */
  function changeMany(
    ids: readonly string[],
    busyIds: readonly string[],
    each: (api: NotificationSettingsApi, id: string) => Promise<void>,
    done: (count: number) => string,
    name: (id: string) => string,
  ) {
    const unique = [...new Set(ids)];
    busyChannels.value = [...busyChannels.value, ...busyIds];
    return change(async (api) => {
      const refusals: string[] = [];
      for (const id of unique) {
        try {
          await each(api, id);
        } catch (reason) {
          refusals.push(`${name(id)}: ${errorText(reason)}`);
        }
      }
      if (refusals.length > 0)
        throw new Error(
          `${String(unique.length - refusals.length)} of ${String(unique.length)} done. ${refusals.join(' · ')}`,
        );
      return done(unique.length);
    }).finally(() => {
      // One entry per operation, as `withChannel` keeps them (HS2-YAME3D).
      let remaining = [...busyChannels.value];
      for (const id of busyIds) {
        const index = remaining.indexOf(id);
        if (index >= 0) remaining = remaining.filter((_busy, at) => at !== index);
      }
      busyChannels.value = remaining;
    });
  }

  const channelLabel = (id: string) => {
    const channel = config.value?.channels.find((item) => item.id === id);
    return channel?.label ?? id;
  };
  const ruleLabel = (id: string) => id;

  /** HS2-Q10YY2: send a test to each selected channel. One channel is `testChannel`. */
  const testChannels = (ids: readonly string[]) => {
    const [only] = ids;
    if (ids.length === 1 && only !== undefined) return testChannel(only);
    return changeMany(
      ids,
      ids,
      async (api, id) => {
        const record = await api.testNotificationChannel(id);
        if (record.outcome !== 'delivered') throw new Error(record.error ?? 'The test notification was not delivered.');
      },
      (count) => `${String(count)} test notifications sent.`,
      channelLabel,
    );
  };

  /** HS2-Q10YY2: enable or disable each selected channel. One channel is `setChannelEnabled`. */
  const setChannelsEnabled = (ids: readonly string[], enabled: boolean) => {
    const [only] = ids;
    if (ids.length === 1 && only !== undefined) return setChannelEnabled(only, enabled);
    return changeMany(
      ids,
      ids,
      async (api, id) => {
        const channel = config.value?.channels.find((item) => item.id === id);
        if (!channel) return;
        await api.saveNotificationChannel(id, {
          notifier: channel.notifier,
          label: channel.label,
          enabled,
          settings: channel.settings,
          quiet_hours: channel.quiet_hours,
          max_per_hour: channel.max_per_hour,
        });
      },
      (count) => `${String(count)} channels ${enabled ? 'enabled' : 'disabled'}.`,
      channelLabel,
    );
  };

  /** HS2-Q10YY2: remove each selected channel, with the rules that used only it. */
  const removeChannels = (ids: readonly string[]) => {
    const [only] = ids;
    if (ids.length === 1 && only !== undefined) return removeChannel(only);
    let rules = 0;
    return changeMany(
      ids,
      ids,
      async (api, id) => {
        rules += (await api.removeNotificationChannel(id)).removed_rules.length;
      },
      (count) =>
        rules
          ? `${String(count)} channels removed with ${rules === 1 ? '1 rule' : `${String(rules)} rules`} that used only them.`
          : `${String(count)} channels removed.`,
      channelLabel,
    );
  };

  /** HS2-Q10YY2: remove each selected rule. One rule is `removeRule`. */
  const removeRules = (ids: readonly string[]) => {
    const [only] = ids;
    if (ids.length === 1 && only !== undefined) return removeRule(only);
    return changeMany(
      ids,
      [],
      async (api, id) => {
        await api.removeNotificationRule(id);
      },
      (count) => `${String(count)} rules removed.`,
      ruleLabel,
    );
  };

  /** Save one delivery option; an empty link origin clears it, an empty number keeps the default. */
  function saveOption(name: 'link-base' | 'grace' | 'idle', raw: string) {
    const value = raw.trim();
    return change(async (api) => {
      if (name === 'link-base') {
        await api.saveNotificationLinkBase(value || null);
        return 'Link origin saved.';
      }
      const number = Number(value);
      if (!value || !Number.isInteger(number) || number < 0) throw new Error('Enter a whole number.');
      await api.saveNotificationProjectTiming(name === 'grace' ? { grace_seconds: number } : { idle_minutes: number });
      return 'Project timing saved.';
    });
  }

  return {
    notifiers,
    config,
    deliveries,
    message,
    status,
    channelEditor,
    ruleEditor,
    busyChannels,
    viewChoices,
    refresh,
    openChannelEditor,
    chooseNotifier,
    chooseChannelField,
    closeChannelEditor,
    saveChannel,
    testChannel,
    setChannelEnabled,
    trustChannel,
    removeChannel,
    openRuleEditor,
    closeRuleEditor,
    saveRule,
    removeRule,
    testChannels,
    setChannelsEnabled,
    removeChannels,
    removeRules,
    saveOption,
  };
}

/** The notification settings controller. */
export type NotificationSettings = ReturnType<typeof createNotificationSettings>;
