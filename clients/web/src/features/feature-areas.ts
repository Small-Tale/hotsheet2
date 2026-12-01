import { computed, signal } from 'kerfjs';

import type { ChangeEvent } from '../api';
import {
  FEATURE_AREAS,
  type FeatureId,
  featureOn,
  featureSettings,
  type FeatureSettingsChange,
  type FeatureSettingsView,
  restoreFeatureDefaults,
} from '../feature-areas';

/** The server calls App Settings › Features makes (HS2-3GJZGG). */
export interface FeatureAreasApi {
  featureSettings(): Promise<FeatureSettingsView>;
  saveFeatureSettings(change: FeatureSettingsChange): Promise<FeatureSettingsView>;
}

export interface FeatureAreasControllerDependencies {
  /** The API of the server this client talks to, once a project is open. */
  api: () => FeatureAreasApi | undefined;
  /** The app toast for the latest pressed write (HS2-76HTJ0). */
  notify?: (message: string) => void;
}

type FeatureSwitch = { id: FeatureId; restore?: ((checked: boolean) => void) | undefined };
type WriteFeedback = { success: string; failure: string; control?: FeatureSwitch };

/** The change event kind that announces a feature-settings change. */
export const FEATURE_SETTINGS_EVENT = 'feature_settings';

const message = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));

/**
 * Keeps the shared `featureSettings` signal current (HS2-3GJZGG). It reads once when a project opens,
 * re-reads once per new `feature_settings` change event and on each stream resync, and never on a
 * timer. Each switch saves immediately. The latest write is announced and a failed save keeps its
 * reason beside the settings while the controller re-reads the confirmed value.
 */
export function createFeatureAreasController(dependencies: FeatureAreasControllerDependencies) {
  const readError = signal('');
  const saveError = signal('');
  const settingsMessage = computed(() => [saveError.value, readError.value].filter(Boolean).join(' · '));
  const pendingSwitches = new Map<FeatureId, FeatureSwitch>();
  let generation = 0;
  let writeGeneration = 0;

  async function refresh() {
    const api = dependencies.api();
    if (!api) return;
    const request = ++generation;
    try {
      const value = await api.featureSettings();
      if (request !== generation) return;
      featureSettings.value = value;
      readError.value = '';
    } catch (reason) {
      // An older server has no feature route: every feature keeps its registered default.
      if (request === generation) readError.value = message(reason);
    }
  }

  let read: Promise<void> | undefined,
    readAgain = false,
    /** The newest event cursor acted on; reset on resync because a restarted server restarts its cursors. */
    seenEvent: number | undefined;

  /** Re-read now, or once more after the read already in flight. */
  function reread(): Promise<void> {
    if (read) {
      readAgain = true;
      return read;
    }
    const again = () => readAgain;
    read = (async () => {
      for (;;) {
        readAgain = false;
        await refresh();
        if (!again()) return;
      }
    })().finally(() => {
      read = undefined;
    });
    return read;
  }

  /** Feed change events from any project stream; the same event seen through several streams reads once. */
  function applyEvents(events: readonly ChangeEvent[]): Promise<void> | undefined {
    let fresh = false;
    for (const event of events) {
      if (event.kind !== FEATURE_SETTINGS_EVENT) continue;
      if (event.cursor === undefined || seenEvent === undefined || event.cursor > seenEvent) fresh = true;
      if (event.cursor !== undefined) seenEvent = Math.max(seenEvent ?? event.cursor, event.cursor);
    }
    return fresh ? reread() : undefined;
  }

  /** A change stream (re)started or overflowed: an event may have been missed. */
  function resync(): Promise<void> {
    seenEvent = undefined;
    return reread();
  }

  async function save(change: FeatureSettingsChange, feedback: WriteFeedback) {
    const api = dependencies.api();
    if (!api) return;
    const request = ++generation,
      write = ++writeGeneration,
      control = feedback.control;
    if (control) pendingSwitches.set(control.id, control);
    saveError.value = '';
    let value: FeatureSettingsView;
    try {
      value = await api.saveFeatureSettings(change);
    } catch (reason) {
      // Another control can own the latest toast while this refused switch still needs restoring.
      if (control && pendingSwitches.get(control.id) === control) control.restore?.(featureOn(control.id));
      if (write !== writeGeneration) return;
      const detail = message(reason);
      saveError.value = detail;
      dependencies.notify?.(`${feedback.failure} ${detail}`.trim());
      if (request === generation) await refresh();
      return;
    } finally {
      if (control && pendingSwitches.get(control.id) === control) pendingSwitches.delete(control.id);
    }
    if (request === generation) {
      featureSettings.value = value;
      readError.value = '';
    }
    if (write !== writeGeneration) return;
    // A newer read can own the snapshot while Defaults still owns the latest press.
    if (!control) {
      for (const [id, pending] of pendingSwitches) pending.restore?.(featureOn(id));
      pendingSwitches.clear();
    }
    dependencies.notify?.(feedback.success);
  }

  /** A Features switch changed. */
  function setFeature(id: string, on: boolean, restore?: (checked: boolean) => void): Promise<void> | undefined {
    const area = FEATURE_AREAS.find((candidate) => candidate.id === id);
    if (!area) return undefined;
    return save(
      { [area.id]: on },
      {
        success: `${area.label} ${on ? 'enabled' : 'disabled'}.`,
        failure: `Could not ${on ? 'enable' : 'disable'} ${area.label}.`,
        control: { id: area.id, restore },
      },
    );
  }

  return {
    settingsMessage,
    refresh,
    applyEvents,
    resync,
    setFeature,
    restoreDefaults: () =>
      save(restoreFeatureDefaults(), {
        success: 'Feature defaults restored.',
        failure: 'Could not restore feature defaults.',
      }),
  };
}

export type FeatureAreasController = ReturnType<typeof createFeatureAreasController>;
