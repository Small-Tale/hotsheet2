import { afterEach, describe, expect, it, vi } from 'vitest';

import type { ChangeEvent } from '../api';
import type { ChangeEventKind } from '../change-stream-protocol';
import {
  FEATURE_AREAS,
  featureOn,
  featureSettings,
  type FeatureSettingsChange,
  type FeatureSettingsView,
  resetFeatureSettings,
} from '../feature-areas';
import { defined } from '../test-defined';
import { createFeatureAreasController, type FeatureAreasApi } from './feature-areas';

const view = (effective: Record<string, boolean>): FeatureSettingsView => ({
  defaults: Object.fromEntries(FEATURE_AREAS.map((area) => [area.id, area.defaultOn])),
  configured: {},
  effective: { ...Object.fromEntries(FEATURE_AREAS.map((area) => [area.id, area.defaultOn])), ...effective },
});
const event = (cursor: number | undefined, kind: ChangeEventKind = 'feature_settings'): ChangeEvent => ({
  cursor,
  store: '',
  kind,
  id: '',
  slug: '',
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, failed) => {
    resolve = done;
    reject = failed;
  });
  return { promise, resolve, reject };
}

afterEach(() => {
  resetFeatureSettings();
});

describe('feature areas controller (HS2-3GJZGG)', () => {
  it('reads once, re-reads once per new event, ignores repeats and other kinds, and re-reads on resync', async () => {
    const read = vi.fn(async () => view({ drive: true }));
    const api: FeatureAreasApi = { featureSettings: read, saveFeatureSettings: vi.fn() };
    const controller = createFeatureAreasController({ api: () => api });
    await controller.refresh();
    expect(featureOn('drive')).toBe(true);
    expect(controller.applyEvents([event(3, 'updated')])).toBeUndefined();
    await controller.applyEvents([event(4)]);
    // The same event through a second project stream reads nothing more.
    expect(controller.applyEvents([event(4)])).toBeUndefined();
    await controller.applyEvents([event(5)]);
    expect(read).toHaveBeenCalledTimes(3);
    // A restarted server restarts its cursors: a resync forgets the last one.
    await controller.resync();
    await controller.applyEvents([event(1)]);
    expect(read).toHaveBeenCalledTimes(5);
  });

  it('coalesces events that arrive during a read into one more read', async () => {
    const reads = [deferred<FeatureSettingsView>(), deferred<FeatureSettingsView>()];
    let call = 0;
    const read = vi.fn(() => defined(reads[call++]).promise);
    const api: FeatureAreasApi = { featureSettings: read, saveFeatureSettings: vi.fn() };
    const controller = createFeatureAreasController({ api: () => api });
    const first = controller.applyEvents([event(1)]);
    void controller.applyEvents([event(2)]);
    void controller.applyEvents([event(3)]);
    defined(reads[0]).resolve(view({ drive: false }));
    await Promise.resolve();
    await Promise.resolve();
    defined(reads[1]).resolve(view({ drive: true }));
    await first;
    expect(read).toHaveBeenCalledTimes(2);
    expect(featureOn('drive')).toBe(true);
  });

  it('HS2-76HTJ0 announces accepted switches and defaults and retains a refused save', async () => {
    const save = vi.fn(async (change: FeatureSettingsChange) => view(change as Record<string, boolean>));
    const api: FeatureAreasApi = {
      featureSettings: vi.fn(async () => view({ standby: true })),
      saveFeatureSettings: save,
    };
    const notify = vi.fn(),
      restore = vi.fn();
    const controller = createFeatureAreasController({ api: () => api, notify });
    await controller.setFeature('standby', false);
    expect(save).toHaveBeenLastCalledWith({ standby: false });
    expect(featureOn('standby')).toBe(false);
    expect(controller.setFeature('teleport', true)).toBeUndefined();
    await controller.restoreDefaults();
    const restored = save.mock.calls.at(-1)![0];
    expect(Object.values(restored).every((value) => value === null)).toBe(true);
    expect(notify.mock.calls).toEqual([['Standby disabled.'], ['Feature defaults restored.']]);

    save.mockRejectedValueOnce(new Error('settings.json is read-only'));
    await controller.setFeature('standby', false, restore);
    expect(controller.settingsMessage.value).toBe('settings.json is read-only');
    expect(featureOn('standby')).toBe(true);
    expect(restore).toHaveBeenCalledTimes(1);
    expect(notify).toHaveBeenLastCalledWith('Could not disable Standby. settings.json is read-only');
    // A later successful save clears the message.
    await controller.setFeature('drive', true);
    expect(controller.settingsMessage.value).toBe('');
  });

  it('HS2-76HTJ0 reports a write after an intervening event read without applying its stale snapshot', async () => {
    const pending = deferred<FeatureSettingsView>(),
      notify = vi.fn();
    const controller = createFeatureAreasController({
      api: () => ({
        featureSettings: async () => view({ drive: true, 'workers-view': false }),
        saveFeatureSettings: () => pending.promise,
      }),
      notify,
    });

    const writing = controller.setFeature('drive', true);
    await controller.applyEvents([event(17)]);
    pending.resolve(view({ drive: true, 'workers-view': true }));
    await writing;

    expect(notify.mock.calls).toEqual([['Drive with AI enabled.']]);
    expect(featureOn('workers-view')).toBe(false);
  });

  it('HS2-76HTJ0 keeps a failed recovery read distinct from the refused write', async () => {
    const failure = new Error('settings.json is read-only');
    const notify = vi.fn();
    const read = vi.fn(async () => view({ drive: true })).mockRejectedValueOnce(new Error('client offline'));
    const controller = createFeatureAreasController({
      api: () => ({ featureSettings: read, saveFeatureSettings: vi.fn().mockRejectedValue(failure) }),
      notify,
    });
    await controller.restoreDefaults();
    expect(controller.settingsMessage.value).toContain(failure.message);
    expect(controller.settingsMessage.value).toContain('client offline');
    expect(notify.mock.calls).toEqual([['Could not restore feature defaults. settings.json is read-only']]);
    await controller.applyEvents([event(2)]);
    expect(controller.settingsMessage.value).toBe(failure.message);
    expect(featureOn('drive')).toBe(true);
    expect(notify).toHaveBeenCalledTimes(1);
  });

  it('HS2-76HTJ0 ignores an older refusal after a newer action settles', async () => {
    const earlier = deferred<FeatureSettingsView>(),
      restore = vi.fn(),
      notify = vi.fn();
    const save = vi.fn(async () => view({ drive: true })).mockImplementationOnce(() => earlier.promise);
    const controller = createFeatureAreasController({
      api: () => ({ featureSettings: vi.fn(), saveFeatureSettings: save }),
      notify,
    });
    const old = controller.setFeature('drive', false, restore);
    await controller.setFeature('drive', true);
    earlier.reject(new Error('old refusal'));
    await old;
    expect(featureOn('drive')).toBe(true);
    expect(restore).not.toHaveBeenCalled();
    expect(controller.settingsMessage.value).toBe('');
    expect(notify.mock.calls).toEqual([['Drive with AI enabled.']]);
  });

  it('HS2-76HTJ0 restores a refused switch without replacing a different switch outcome', async () => {
    const earlier = deferred<FeatureSettingsView>(),
      restore = vi.fn(),
      notify = vi.fn();
    const save = vi.fn(async () => view({ 'ai-chat': true })).mockImplementationOnce(() => earlier.promise);
    const controller = createFeatureAreasController({
      api: () => ({ featureSettings: vi.fn(), saveFeatureSettings: save }),
      notify,
    });
    const old = controller.setFeature('drive', true, restore);
    await controller.setFeature('ai-chat', true);
    earlier.reject(new Error('Drive save refused'));
    await old;
    expect(restore).toHaveBeenCalledTimes(1);
    expect(restore).toHaveBeenCalledWith(false);
    expect(featureOn('drive')).toBe(false);
    expect(featureOn('ai-chat')).toBe(true);
    expect(controller.settingsMessage.value).toBe('');
    expect(notify.mock.calls).toEqual([['AI chat enabled.']]);
  });

  it('HS2-76HTJ0 restores pending controls after Defaults without replacing a newer read', async () => {
    const earlier = deferred<FeatureSettingsView>(),
      defaults = deferred<FeatureSettingsView>(),
      restore = vi.fn(),
      notify = vi.fn();
    const save = vi.fn(() => defaults.promise).mockImplementationOnce(() => earlier.promise);
    const controller = createFeatureAreasController({
      api: () => ({
        featureSettings: async () => view({ commands: false }),
        saveFeatureSettings: save,
      }),
      notify,
    });
    const old = controller.setFeature('drive', true, restore);
    const resetting = controller.restoreDefaults();
    await controller.applyEvents([event(17)]);
    defaults.resolve(view({}));
    await resetting;
    expect(featureOn('commands')).toBe(false);
    expect(restore.mock.calls).toEqual([[false]]);
    earlier.reject(new Error('Drive save refused'));
    await old;
    expect(restore).toHaveBeenCalledTimes(1);
    expect(controller.settingsMessage.value).toBe('');
    expect(notify.mock.calls).toEqual([['Feature defaults restored.']]);
  });

  it('keeps defaults when no project is open or the server has no feature route', async () => {
    const none = createFeatureAreasController({ api: () => undefined });
    await none.refresh();
    expect(featureSettings.value).toBeUndefined();
    const old = createFeatureAreasController({
      api: () => ({
        featureSettings: () => Promise.reject(new Error('404')),
        saveFeatureSettings: vi.fn(),
      }),
    });
    await old.refresh();
    expect(featureOn('commands')).toBe(true);
    expect(featureOn('workers-view')).toBe(false);
    expect(featureOn('drive')).toBe(false);
    expect(old.settingsMessage.value).toBe('404');
  });
});
