import { signal } from 'kerfjs';

import type { SettingProvenance, SettingScope } from '../api';
import { planSettingScopeMove, planSettingScopeReset } from '../setting-scopes';

/** The registry routes one project's settings views read and write (HS2-Y3D3SW). */
export interface SettingScopeClient {
  settingsProvenance(checkoutId: string, keys?: readonly string[]): Promise<SettingProvenance[]>;
  saveSettingScope(checkoutId: string, key: string, scope: SettingScope, value: unknown): Promise<SettingProvenance>;
  resetSettingScope(checkoutId: string, key: string, scope: SettingScope): Promise<SettingProvenance>;
}

export interface SettingScopeDependencies {
  /** The open project's client, or undefined when `projectId` is no longer open. */
  client: (projectId: string, quiet?: boolean) => SettingScopeClient | undefined;
  /** Re-read the view that shows `key` after its value moved or reset, so the control shows it. */
  refreshView: (projectId: string, key: string) => unknown;
  /** A write landed in the committed shared settings (HS2-BDW1BN: toast after a shared write). */
  sharedWrite: () => void;
  notifyFailure: (message: string) => void;
}

const errorText = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));

/**
 * The open project's setting provenance for the effective-first settings views (HS2-KGAA88): where each
 * registered key's value comes from, the scope an edit writes to, and the scope chip's moves and resets.
 */
export function createSettingScopeSettings({
  client,
  refreshView,
  sharedWrite,
  notifyFailure,
}: SettingScopeDependencies) {
  const provenance = signal<Record<string, Readonly<Record<string, SettingProvenance | undefined>> | undefined>>({});
  const busy = signal<readonly string[]>([]);

  const forProject = (projectId: string) => provenance.value[projectId] ?? {};
  const store = (projectId: string, entries: readonly SettingProvenance[]) => {
    provenance.value = {
      ...provenance.value,
      [projectId]: { ...forProject(projectId), ...Object.fromEntries(entries.map((entry) => [entry.key, entry])) },
    };
  };
  const setBusy = (key: string, on: boolean) => {
    busy.value = on ? [...busy.value.filter((item) => item !== key), key] : busy.value.filter((item) => item !== key);
  };

  async function refresh(projectId: string, keys: readonly string[], quiet = false) {
    const api = client(projectId, quiet);
    if (!api) return;
    try {
      store(projectId, await api.settingsProvenance(projectId, keys));
    } catch {
      // A server without the registry routes leaves the chips out; the controls still work.
    }
  }

  /** The scope an edit of `key` writes to: its current source, else its default scope. */
  function writeScope(projectId: string, key: string): SettingScope | undefined {
    const entry = forProject(projectId)[key];
    return entry ? (entry.source ?? entry.default_scope) : undefined;
  }

  /** Write `value` for `key` to its write scope; returns the new provenance, or undefined without one. */
  async function write(projectId: string, key: string, value: unknown): Promise<SettingProvenance | undefined> {
    const scope = writeScope(projectId, key),
      api = client(projectId);
    if (!scope || !api) return undefined;
    const next = await api.saveSettingScope(projectId, key, scope, value);
    store(projectId, [next]);
    if (scope === 'shared') sharedWrite();
    return next;
  }

  /** Note a write a feature route made (always to its default scope), so the chip and toast follow. */
  async function afterFeatureWrite(projectId: string, key: string) {
    await refresh(projectId, [key], true);
    if (writeScope(projectId, key) === 'shared') sharedWrite();
  }

  async function run(projectId: string, key: string, writes: { set?: SettingScope; unset?: SettingScope }) {
    const api = client(projectId),
      entry = forProject(projectId)[key];
    if (!api || !entry || (!writes.set && !writes.unset)) return;
    setBusy(key, true);
    try {
      let next = entry;
      // From the built-in default, the chosen scope stores the value the view shows (HS2-BDW1BN).
      if (writes.set)
        next = await api.saveSettingScope(projectId, key, writes.set, entry.effective ?? entry.built_in ?? null);
      if (writes.unset) next = await api.resetSettingScope(projectId, key, writes.unset);
      store(projectId, [next]);
      if (writes.set === 'shared' || writes.unset === 'shared') sharedWrite();
      await refreshView(projectId, key);
    } catch (reason) {
      notifyFailure(errorText(reason));
      await refresh(projectId, [key], true);
    } finally {
      setBusy(key, false);
    }
  }

  return {
    provenance: (projectId: string, key: string): SettingProvenance | undefined => forProject(projectId)[key],
    busy: (key: string) => busy.value.includes(key),
    refresh,
    writeScope,
    write,
    afterFeatureWrite,
    move: (projectId: string, key: string, target: SettingScope) => {
      const entry = forProject(projectId)[key];
      return entry ? run(projectId, key, planSettingScopeMove(entry, target)) : Promise.resolve();
    },
    reset: (projectId: string, key: string) => {
      const entry = forProject(projectId)[key];
      return entry ? run(projectId, key, planSettingScopeReset(entry)) : Promise.resolve();
    },
    clear: () => {
      provenance.value = {};
      busy.value = [];
    },
  };
}

export type SettingScopeSettings = ReturnType<typeof createSettingScopeSettings>;
