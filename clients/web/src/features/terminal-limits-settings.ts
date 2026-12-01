import { signal } from 'kerfjs';

import type { TerminalLimits } from '../api';
import { isRemoteClient } from '../client-origin';
import {
  applyTerminalLimits,
  isPhoneDevice,
  resolveClientTerminalLimits,
  type TerminalLimitContext,
} from '../terminal-limits';

/** The server calls the terminal-limits controller makes. */
export interface TerminalLimitsApi {
  terminalLimits(): Promise<TerminalLimits>;
  saveTerminalLimits(value: TerminalLimits['configured']): Promise<TerminalLimits>;
}

export interface TerminalLimitsSettingsDependencies {
  /** The API of the server this client talks to, once a project is open. */
  api: () => TerminalLimitsApi | undefined;
  /** Where this client runs; defaults to the page origin and screen size. */
  context?: () => TerminalLimitContext;
  notify?: (message: string) => void;
}

const browserContext = (): TerminalLimitContext => ({ remote: isRemoteClient(), phone: isPhoneDevice() });

/**
 * Loads, applies, and saves the machine-wide terminal limits (HS2-Y5DYC0). Every answer is applied to
 * the emulators mounted afterward and to the warm-terminal cap at once; the settings page reads the same
 * signals.
 */
export function createTerminalLimitsSettings(dependencies: TerminalLimitsSettingsDependencies) {
  const limits = signal<TerminalLimits | undefined>(undefined),
    readError = signal(''),
    saveError = signal(''),
    context = dependencies.context ?? browserContext;
  let generation = 0;

  function accept(value: TerminalLimits) {
    limits.value = value;
    readError.value = '';
    applyTerminalLimits(value, context());
  }

  async function refresh() {
    const api = dependencies.api();
    if (!api) return;
    const request = ++generation;
    try {
      const value = await api.terminalLimits();
      if (request === generation) accept(value);
    } catch (reason) {
      // An older server has no limits route: keep the conservative defaults already in effect.
      if (request === generation) readError.value = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function save(configured: TerminalLimits['configured']) {
    const api = dependencies.api();
    if (!api) return;
    const request = ++generation;
    saveError.value = '';
    try {
      const value = await api.saveTerminalLimits(configured);
      if (request === generation) accept(value);
    } catch (reason) {
      if (request !== generation) return;
      const failure = `Could not save terminal memory settings. ${reason instanceof Error ? reason.message : String(reason)}`;
      saveError.value = failure;
      dependencies.notify?.(failure);
      await refresh();
    }
  }

  /** The defaults this device uses instead of the server machine's, or `undefined` when they match. */
  function deviceDefaults(): { historyLines: number; warmTerminals: number } | undefined {
    const current = context();
    if (!current.remote && !current.phone) return undefined;
    const resolved = resolveClientTerminalLimits(undefined, current);
    return { historyLines: resolved.historyLines, warmTerminals: resolved.warmTerminals };
  }

  return { limits, readError, saveError, refresh, save, deviceDefaults };
}

/** The terminal-limits controller. */
export type TerminalLimitsSettings = ReturnType<typeof createTerminalLimitsSettings>;

/** The configured value a settings choice stands for: `null` for "default", else the chosen number. */
export function terminalLimitChoiceValue(choice: string | undefined): number | null {
  if (choice === undefined || choice === '' || choice === 'default') return null;
  const value = Number(choice);
  return Number.isFinite(value) ? value : null;
}
