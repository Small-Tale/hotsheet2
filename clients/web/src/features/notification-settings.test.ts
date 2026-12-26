import { describe, expect, it, vi } from 'vitest';

import type {
  NotificationChannel,
  NotificationConfig,
  NotificationDelivery,
  NotificationRule,
  NotifierDescriptor,
} from '../api';
import { CHANNEL_FIELD, RULE_FIELD } from '../notification-settings-model';
import { defined } from '../test-defined';
import { createNotificationSettings, type NotificationSettingsApi } from './notification-settings';

const ntfy: NotifierDescriptor = {
  id: 'ntfy',
  display_name: 'ntfy Push',
  description: '',
  capabilities: {
    formats: ['markdown'],
    max_title_bytes: 250,
    max_body_bytes: 4096,
    attachments: { max_count: 1, max_bytes: 1, max_total_bytes: 1, images_only: false },
    priority: true,
    click_url: true,
    audio: false,
  },
  settings: [
    { key: 'topic', label: 'Topic', type: 'string', required: true },
    { key: 'token', label: 'Access Token', type: 'secret', required: false },
  ],
  source: { kind: 'built_in' },
};

/** A fake with the server's shapes that records calls and stores channels and rules like the admin workflow. */
function fakeApi(options: { failSave?: string; testOutcome?: NotificationDelivery['outcome'] } = {}) {
  const calls: string[] = [];
  const config: NotificationConfig = { version: 1, channels: [], rules: [] };
  const delivery = (outcome: NotificationDelivery['outcome']): NotificationDelivery => ({
    id: 'd1',
    at: '2026-10-29T00:00:00Z',
    event: 'test',
    channel: 'phone',
    notifier: 'ntfy',
    outcome,
    attempts: 1,
    truncated: false,
    omitted_attachments: 0,
    error: outcome === 'failed' ? 'ntfy refused the message (400)' : undefined,
  });
  const api: NotificationSettingsApi = {
    notifiers: () => Promise.resolve({ notifiers: [ntfy], load_errors: [] }),
    notificationConfig: () => Promise.resolve(structuredClone(config)),
    notificationDeliveries: () => Promise.resolve([]),
    saveNotificationChannel: (id, body) => {
      calls.push(`PUT channel ${id} ${JSON.stringify(body.settings)} enabled=${body.enabled}`);
      if (options.failSave) return Promise.reject(new Error(options.failSave));
      const channel: NotificationChannel = { id, ...body };
      config.channels = [...config.channels.filter((c) => c.id !== id), channel];
      return Promise.resolve(channel);
    },
    saveNotificationChannelSecret: (id, field) => {
      calls.push(`PUT secret ${id} ${field}`);
      return Promise.resolve(undefined);
    },
    removeNotificationChannel: (id) => {
      calls.push(`DELETE channel ${id}`);
      config.channels = config.channels.filter((c) => c.id !== id);
      const removed = config.rules.filter((r) => r.channels.every((c) => c === id)).map((r) => r.id);
      config.rules = config.rules.filter((r) => !removed.includes(r.id));
      return Promise.resolve({ removed: true, removed_rules: removed, deleted_secrets: [] });
    },
    testNotificationChannel: (id) => {
      calls.push(`POST test ${id}`);
      return Promise.resolve(delivery(options.testOutcome ?? 'delivered'));
    },
    trustNotificationChannel: (id) => {
      calls.push(`POST trust ${id}`);
      return Promise.resolve(defined(config.channels[0]));
    },
    saveNotificationRule: (id, rule) => {
      calls.push(`PUT rule ${id} ${rule.events.join(',')}`);
      config.rules = [...config.rules.filter((r) => r.id !== id), { id, ...rule }];
      return Promise.resolve({ id, ...rule });
    },
    removeNotificationRule: (id) => {
      calls.push(`DELETE rule ${id}`);
      config.rules = config.rules.filter((r) => r.id !== id);
      return Promise.resolve(undefined);
    },
    saveNotificationLinkBase: (url) => {
      calls.push(`PUT link ${String(url)}`);
      return Promise.resolve(undefined);
    },
    saveNotificationProjectTiming: (timing) => {
      calls.push(`PUT timing ${JSON.stringify(timing)}`);
      return Promise.resolve(timing);
    },
  };
  return { api, calls, config };
}

const addPhone = async (settings: ReturnType<typeof createNotificationSettings>) => {
  settings.openChannelEditor();
  await settings.saveChannel({
    [CHANNEL_FIELD.label]: 'Phone',
    [CHANNEL_FIELD.setting('topic')]: 'hs',
    [CHANNEL_FIELD.setting('token')]: 'tk',
  });
};

describe('notification settings controller (HS2-DPBJJA)', () => {
  it('adds a channel, stores its credential separately, closes the editor, and reloads', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    expect(settings.notifiers.value?.notifiers[0]?.id).toBe('ntfy');
    await addPhone(settings);
    expect(fake.calls).toEqual(['PUT channel phone {"topic":"hs"} enabled=true', 'PUT secret phone token']);
    expect(settings.channelEditor.value).toBeUndefined();
    expect(settings.config.value?.channels.map((c) => c.id)).toEqual(['phone']);
    expect(settings.status.value).toBe('Channel added.');
  });

  it('keeps the editor open with the reason on invalid input or a server refusal', async () => {
    const fake = fakeApi({ failSave: 'channel phone: setting topic must be a string' });
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    settings.openChannelEditor();
    await settings.saveChannel({});
    expect(settings.channelEditor.value?.error).toBe('Topic is required.');
    expect(fake.calls).toEqual([]);
    await settings.saveChannel({ [CHANNEL_FIELD.setting('topic')]: 'hs' });
    expect(settings.channelEditor.value).toMatchObject({
      busy: false,
      error: 'channel phone: setting topic must be a string',
    });
    settings.closeChannelEditor();
    expect(settings.channelEditor.value).toBeUndefined();
  });

  it('edits keep the channel id and notifier, and the notifier can change only while adding', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    await addPhone(settings);
    settings.openChannelEditor('phone');
    settings.chooseNotifier('email');
    expect(settings.channelEditor.value).toMatchObject({ id: 'phone', notifier: 'ntfy' });
    await settings.saveChannel({ [CHANNEL_FIELD.setting('topic')]: 'hs2' });
    expect(fake.calls.at(-1)).toBe('PUT channel phone {"topic":"hs2"} enabled=true');
    expect(settings.status.value).toBe('Channel saved.');
    settings.openChannelEditor();
    settings.chooseNotifier('email');
    expect(settings.channelEditor.value?.notifier).toBe('email');
  });

  it('keeps controlled select choices across re-renders until the dialog closes (HS2-NNC8BG)', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    settings.chooseChannelField(CHANNEL_FIELD.quietStart, '22:00');
    expect(settings.channelEditor.value).toBeUndefined();
    settings.openChannelEditor();
    settings.chooseChannelField(CHANNEL_FIELD.quietStart, '22:00');
    settings.chooseChannelField(CHANNEL_FIELD.quietEnd, '07:15');
    settings.chooseChannelField(CHANNEL_FIELD.quietStart, '23:00');
    settings.chooseNotifier('email');
    expect(settings.channelEditor.value?.fields).toEqual({
      [CHANNEL_FIELD.quietStart]: '23:00',
      [CHANNEL_FIELD.quietEnd]: '07:15',
    });
    settings.closeChannelEditor();
    settings.openChannelEditor();
    expect(settings.channelEditor.value?.fields).toBeUndefined();
  });

  it('tests, disables, trusts, and removes, reporting a failed test in place', async () => {
    const fake = fakeApi({ testOutcome: 'failed' });
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    await addPhone(settings);
    await settings.testChannel('phone');
    expect(settings.message.value).toBe('ntfy refused the message (400)');
    expect(settings.busyChannels.value).toEqual([]);
    await settings.setChannelEnabled('phone', false);
    expect(settings.config.value?.channels[0]?.enabled).toBe(false);
    expect(settings.message.value).toBe('');
    await settings.trustChannel('phone');
    expect(settings.status.value).toBe('Plugin approved.');
    await settings.saveRule({}, [], []);
    settings.openRuleEditor();
    await settings.saveRule({ [RULE_FIELD.label]: 'Stopped' }, ['project.stopped'], ['phone']);
    expect(settings.config.value?.rules.map((r) => r.id)).toEqual(['stopped']);
    await settings.removeChannel('phone');
    expect(settings.status.value).toBe('Channel removed with 1 rule that used only it.');
    expect(settings.config.value).toMatchObject({ channels: [], rules: [] });
  });

  it('editing a rule keeps its saved-view filter (HS2-G8NXNC)', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    await addPhone(settings);
    const views = [{ checkout: 'web-1a2b', view: 'needs-docs' }];
    fake.config.rules = [
      {
        id: 'docs',
        events: ['ticket.status_changed'],
        channels: ['phone'],
        enabled: true,
        filter: { views },
        cooldown_seconds: 0,
      },
    ];
    await settings.refresh();
    settings.openRuleEditor('docs');
    await settings.saveRule({ [RULE_FIELD.tags]: 'release' }, ['ticket.status_changed'], ['phone']);
    expect(fake.config.rules).toEqual([expect.objectContaining({ id: 'docs', filter: { tags: ['release'], views } })]);
  });

  it('HS2-HKVVQQ editing a disabled rule keeps it disabled; editing an enabled one keeps it on', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    await addPhone(settings);
    const rule = (id: string, enabled: boolean) => ({
      id,
      events: ['ticket.blocked'],
      channels: ['phone'],
      enabled,
      cooldown_seconds: 0,
    });
    fake.config.rules = [rule('quiet-builds', false), rule('loud', true)];
    await settings.refresh();
    settings.openRuleEditor('quiet-builds');
    await settings.saveRule({ [RULE_FIELD.tags]: 'ci' }, ['ticket.blocked'], ['phone']);
    settings.openRuleEditor('loud');
    await settings.saveRule({ [RULE_FIELD.tags]: 'ci' }, ['ticket.blocked'], ['phone']);
    expect(fake.config.rules).toEqual([
      expect.objectContaining({ id: 'quiet-builds', enabled: false, filter: { tags: ['ci'] } }),
      expect.objectContaining({ id: 'loud', enabled: true, filter: { tags: ['ci'] } }),
    ]);
    // A new rule starts on.
    settings.openRuleEditor();
    await settings.saveRule({ [RULE_FIELD.label]: 'Fresh' }, ['ticket.blocked'], ['phone']);
    expect(fake.config.rules.find((item) => item.id !== 'quiet-builds' && item.id !== 'loud')).toMatchObject({
      enabled: true,
    });
  });

  it('offers open projects saved views and saves the checked ones (HS2-DNQFB8)', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({
      api: () => fake.api,
      savedViews: () =>
        Promise.resolve([
          { checkout: 'web-1a2b', project: 'Web', views: [{ id: 'docs', name: 'Needs Docs', query: 'tag:docs' }] },
          { checkout: 'api-9z', project: 'API', views: [] },
        ]),
    });
    await settings.refresh();
    expect(settings.viewChoices.value).toEqual([{ value: 'web-1a2b/docs', label: 'Web · Needs Docs' }]);
    await addPhone(settings);
    settings.openRuleEditor();
    await settings.saveRule({ [RULE_FIELD.label]: 'Docs' }, ['ticket.blocked'], ['phone'], ['web-1a2b/docs']);
    expect(fake.config.rules[0]?.filter).toEqual({ views: [{ checkout: 'web-1a2b', view: 'docs' }] });

    const failing = createNotificationSettings({
      api: () => fake.api,
      savedViews: () => Promise.reject(new Error('x')),
    });
    await failing.refresh();
    expect(failing.viewChoices.value).toEqual([]);
    expect(failing.message.value).toBe('');
  });

  it('validates and saves delivery options', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.saveOption('link-base', ' https://hs.lan ');
    await settings.saveOption('link-base', '');
    await settings.saveOption('idle', '0');
    await settings.saveOption('grace', 'soon');
    expect(fake.calls).toEqual(['PUT link https://hs.lan', 'PUT link null', 'PUT timing {"idle_minutes":0}']);
    expect(settings.message.value).toBe('Enter a whole number.');
  });

  it('a rule editor rejects an empty selection without a request', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    settings.openRuleEditor();
    await settings.saveRule({}, [], ['phone']);
    expect(settings.ruleEditor.value?.error).toBe('Choose at least one event.');
    settings.closeRuleEditor();
    await settings.removeRule('none');
    expect(fake.calls).toEqual(['DELETE rule none']);
  });

  it('does nothing without a server', async () => {
    const settings = createNotificationSettings({ api: () => undefined });
    await settings.refresh();
    expect(await settings.saveOption('idle', '5')).toBe(false);
    expect(settings.config.value).toBeUndefined();
  });
});

describe('HS2-YAME3D notification settings save and refresh races', () => {
  /** A promise the test settles by hand, to hold one request in flight. */
  function gate<T>() {
    let release: (value: T) => void = () => undefined,
      fail: (reason: Error) => void = () => undefined;
    const promise = new Promise<T>((resolve, reject) => {
      release = resolve;
      fail = reject;
    });
    return { promise, release, fail };
  }
  const configWith = (label: string, enabled = true): NotificationConfig => ({
    version: 1,
    channels: [{ id: 'phone', notifier: 'ntfy', label, enabled, settings: { topic: 'hs' } }],
    rules: [],
  });
  const values = { [CHANNEL_FIELD.label]: 'Phone', [CHANNEL_FIELD.setting('topic')]: 'hs' };

  it('an older refresh that resolves after a newer one never replaces the newer configuration', async () => {
    const fake = fakeApi();
    const reads = [gate<NotificationConfig>(), gate<NotificationConfig>()];
    let read = 0;
    fake.api.notificationConfig = () => defined(reads[read++]).promise;
    const settings = createNotificationSettings({ api: () => fake.api });
    const older = settings.refresh(),
      newer = settings.refresh();
    defined(reads[1]).release(configWith('Newer'));
    await newer;
    expect(settings.config.value?.channels[0]?.label).toBe('Newer');
    defined(reads[0]).release(configWith('Older'));
    await older;
    expect(settings.config.value?.channels[0]?.label).toBe('Newer');
    // An older refresh that fails after a newer one succeeded reports nothing.
    reads.push(gate<NotificationConfig>(), gate<NotificationConfig>());
    const failing = settings.refresh(),
      latest = settings.refresh();
    defined(reads[3]).release(configWith('Latest'));
    await latest;
    defined(reads[2]).fail(new Error('connection reset'));
    await failing;
    expect(settings.message.value).toBe('');
    expect(settings.config.value?.channels[0]?.label).toBe('Latest');
  });

  it('a refresh racing a save keeps what the save stored', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    await addPhone(settings);
    const stale = gate<NotificationConfig>(),
      read = fake.api.notificationConfig.bind(fake.api);
    // The category reopens and its refresh reads the old configuration, slowly.
    fake.api.notificationConfig = () => stale.promise;
    const opening = settings.refresh();
    fake.api.notificationConfig = read;
    await settings.setChannelEnabled('phone', false);
    expect(settings.config.value?.channels[0]?.enabled).toBe(false);
    stale.release(configWith('Phone', true));
    await opening;
    expect(settings.config.value?.channels[0]?.enabled).toBe(false);
  });

  it('rapid edit, save, edit, save of one option sends both in order and ends on the last outcome', async () => {
    const fake = fakeApi();
    const writes: { release: (value: unknown) => void }[] = [];
    fake.api.saveNotificationProjectTiming = (timing) => {
      fake.calls.push(`PUT timing ${JSON.stringify(timing)}`);
      const write = gate<unknown>();
      writes.push(write);
      return write.promise;
    };
    const notify = vi.fn();
    const settings = createNotificationSettings({ api: () => fake.api, notify });
    const first = settings.saveOption('grace', '5'),
      second = settings.saveOption('grace', '7');
    // Both writes are in flight, in the order typed.
    expect(fake.calls).toEqual(['PUT timing {"grace_seconds":5}', 'PUT timing {"grace_seconds":7}']);
    // The later write answers first; the earlier one still reports when it lands.
    defined(writes[1]).release(undefined);
    expect(await second).toBe(true);
    defined(writes[0]).release(undefined);
    expect(await first).toBe(true);
    expect(settings.status.value).toBe('Project timing saved.');
    expect(settings.message.value).toBe('');
    // An invalid edit, then a valid one: the next change clears the earlier failure.
    expect(await settings.saveOption('grace', '-1')).toBe(false);
    expect(settings.message.value).toBe('Enter a whole number.');
    const third = settings.saveOption('grace', '9');
    expect(settings.message.value).toBe('');
    defined(writes[2]).release(undefined);
    expect(await third).toBe(true);
    expect(notify.mock.calls.map(([text]) => text as string)).toEqual([
      'Project timing saved.',
      'Project timing saved.',
      'Enter a whole number.',
      'Project timing saved.',
    ]);
  });

  it('keeps a channel busy until its last overlapping operation finishes, in either order', async () => {
    const fake = fakeApi();
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    await addPhone(settings);
    for (const [firstDone, lastDone] of [
      [0, 1],
      [1, 0],
    ]) {
      const delivered = gate<NotificationDelivery>(),
        trusted = gate<NotificationChannel>();
      fake.api.testNotificationChannel = () => delivered.promise;
      fake.api.trustNotificationChannel = () => trusted.promise;
      const settle = [
        () => {
          delivered.release({ outcome: 'delivered' } as NotificationDelivery);
        },
        () => {
          trusted.release({} as NotificationChannel);
        },
      ];
      const runs = [settings.testChannel('phone'), settings.trustChannel('phone')];
      expect(settings.busyChannels.value).toEqual(['phone', 'phone']);
      defined(settle[defined(firstDone)])();
      await runs[defined(firstDone)];
      expect(settings.busyChannels.value).toEqual(['phone']);
      defined(settle[defined(lastDone)])();
      await runs[defined(lastDone)];
      expect(settings.busyChannels.value).toEqual([]);
    }
  });

  it('a second Save while the first is in flight sends nothing', async () => {
    const fake = fakeApi();
    const write = gate<NotificationChannel>(),
      save = fake.api.saveNotificationChannel.bind(fake.api);
    fake.api.saveNotificationChannel = (id, body) => {
      void save(id, body);
      return write.promise;
    };
    const settings = createNotificationSettings({ api: () => fake.api });
    await settings.refresh();
    settings.openChannelEditor();
    const first = settings.saveChannel(values);
    await settings.saveChannel(values);
    expect(fake.calls).toEqual(['PUT channel phone {"topic":"hs"} enabled=true']);
    write.release({} as NotificationChannel);
    await first;
    expect(settings.channelEditor.value).toBeUndefined();
    // The rule dialog ignores a double Save the same way.
    const ruleWrite = gate<NotificationRule>(),
      saveRule = fake.api.saveNotificationRule.bind(fake.api);
    fake.api.saveNotificationRule = (id, rule) => {
      void saveRule(id, rule);
      return ruleWrite.promise;
    };
    settings.openRuleEditor();
    const rule = settings.saveRule({ [RULE_FIELD.label]: 'Stopped' }, ['project.stopped'], ['phone']);
    await settings.saveRule({ [RULE_FIELD.label]: 'Stopped' }, ['project.stopped'], ['phone']);
    expect(fake.calls.filter((call) => call.startsWith('PUT rule'))).toEqual(['PUT rule stopped project.stopped']);
    ruleWrite.release({} as NotificationRule);
    await rule;
    expect(settings.ruleEditor.value).toBeUndefined();
  });

  it('a save that lands after its dialog was dismissed or replaced leaves the open dialog alone', async () => {
    const fake = fakeApi();
    const notify = vi.fn();
    const settings = createNotificationSettings({ api: () => fake.api, notify });
    await settings.refresh();
    await addPhone(settings);
    for (const outcome of ['fail', 'succeed'] as const) {
      const write = gate<NotificationChannel>();
      fake.api.saveNotificationChannel = () => write.promise;
      settings.openChannelEditor('phone');
      const saving = settings.saveChannel(values);
      // Escape dismisses the busy dialog, then the person starts adding a different channel.
      settings.closeChannelEditor();
      settings.openChannelEditor();
      settings.chooseChannelField('priority', 'high');
      const opened = settings.channelEditor.value;
      if (outcome === 'fail') write.fail(new Error('ntfy is unreachable'));
      else write.release({} as NotificationChannel);
      await saving;
      expect(settings.channelEditor.value).toBe(opened);
      expect(settings.channelEditor.value).toMatchObject({ busy: false, fields: { priority: 'high' } });
      expect(settings.channelEditor.value?.error).toBeUndefined();
      settings.closeChannelEditor();
    }
    // The failure that no dialog could show is announced instead of being lost.
    expect(notify).toHaveBeenCalledWith('ntfy is unreachable');
    // A failure while the same dialog stays open shows in it, keeping choices made while saving.
    const write = gate<NotificationChannel>();
    fake.api.saveNotificationChannel = () => write.promise;
    settings.openChannelEditor('phone');
    const saving = settings.saveChannel(values);
    settings.chooseChannelField('priority', 'low');
    write.fail(new Error('ntfy is unreachable'));
    await saving;
    expect(settings.channelEditor.value).toMatchObject({
      id: 'phone',
      busy: false,
      error: 'ntfy is unreachable',
      fields: { priority: 'low' },
    });
    // A rule dialog dismissed during its failing save stays closed.
    fake.api.saveNotificationRule = () => Promise.reject(new Error('rule store is locked'));
    settings.openRuleEditor();
    const rule = settings.saveRule({ [RULE_FIELD.label]: 'Stopped' }, ['project.stopped'], ['phone']);
    settings.closeRuleEditor();
    await rule;
    expect(settings.ruleEditor.value).toBeUndefined();
    expect(notify).toHaveBeenCalledWith('rule store is locked');
  });
});

describe('HS2-Q10YY2 batch commands for selected channels and rules', () => {
  const channel = (id: string, enabled = true): NotificationChannel => ({
    id,
    notifier: 'ntfy',
    label: `Label ${id}`,
    enabled,
    settings: { topic: id },
  });
  async function seeded(options: Parameters<typeof fakeApi>[0] = {}) {
    const fake = fakeApi(options);
    fake.config.channels = [channel('a'), channel('b', false), channel('c')];
    fake.config.rules = [
      { id: 'r1', events: ['ticket.blocked'], channels: ['a'] },
      { id: 'r2', events: ['ticket.blocked'], channels: ['a', 'c'] },
    ] as NotificationRule[];
    const notify = vi.fn();
    const settings = createNotificationSettings({ api: () => fake.api, notify });
    await settings.refresh();
    return { fake, settings, notify };
  }

  it('changes each selected row, then toasts once and reloads once', async () => {
    const { fake, settings, notify } = await seeded();
    const refreshes = vi.spyOn(fake.api, 'notificationConfig');
    const done = settings.setChannelsEnabled(['a', 'c', 'a'], false);
    expect(settings.busyChannels.value).toEqual(['a', 'c', 'a']);
    expect(await done).toBe(true);
    expect(settings.busyChannels.value).toEqual([]);
    expect(fake.calls).toEqual([
      'PUT channel a {"topic":"a"} enabled=false',
      'PUT channel c {"topic":"c"} enabled=false',
    ]);
    expect(notify.mock.calls).toEqual([['2 channels disabled.']]);
    expect(refreshes).toHaveBeenCalledTimes(1);

    fake.calls.length = 0;
    await settings.testChannels(['a', 'b']);
    await settings.removeRules(['r1', 'r2']);
    await settings.removeChannels(['b', 'c']);
    expect(fake.calls).toEqual([
      'POST test a',
      'POST test b',
      'DELETE rule r1',
      'DELETE rule r2',
      'DELETE channel b',
      'DELETE channel c',
    ]);
    expect(notify.mock.calls.slice(1)).toEqual([
      ['2 test notifications sent.'],
      ['2 rules removed.'],
      ['2 channels removed.'],
    ]);
    expect(settings.config.value?.channels.map((entry) => entry.id)).toEqual(['a']);
  });

  it('counts the rules a batch channel removal took with it', async () => {
    const { settings, notify } = await seeded();
    await settings.removeChannels(['a', 'c']);
    expect(notify).toHaveBeenLastCalledWith('2 channels removed with 1 rule that used only them.');
  });

  it('keeps going past a refusal and keeps the named refusals on the page', async () => {
    const { fake, settings, notify } = await seeded({ testOutcome: 'failed' });
    expect(await settings.testChannels(['a', 'c'])).toBe(false);
    expect(fake.calls).toEqual(['POST test a', 'POST test c']);
    const reason = '0 of 2 done. Label a: ntfy refused the message (400) · Label c: ntfy refused the message (400)';
    expect(settings.message.value).toBe(reason);
    expect(notify.mock.calls).toEqual([[reason]]);
  });

  it('runs one row as the single command', async () => {
    const { fake, settings, notify } = await seeded();
    await settings.testChannels(['a']);
    await settings.setChannelsEnabled(['b'], true);
    await settings.removeChannels(['c']);
    await settings.removeRules(['r1']);
    expect(fake.calls).toEqual([
      'POST test a',
      'PUT channel b {"topic":"b"} enabled=true',
      'DELETE channel c',
      'DELETE rule r1',
    ]);
    expect(notify.mock.calls.map(([text]) => String(text))).toEqual([
      'Test notification sent.',
      'Channel enabled.',
      'Channel removed.',
      'Rule removed.',
    ]);
  });
});
