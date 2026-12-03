import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { SettingScope } from '../api';
import { SETTINGS_SCOPE_ACTIONS } from '../interaction-attrs/settings-scope';

/** What a settings view does with a scope chip's choices (HS2-8D5S9E). */
export interface SettingScopeBindings {
  /** Store `key` in `scope` (the menu's Store this setting in / Set a value for). */
  readonly move: (key: string, scope: SettingScope) => void;
  /** Reset `key`: remove it from `scope`, its current source. */
  readonly reset: (key: string, scope: SettingScope) => void;
}

const isScope = (value: string | undefined): value is SettingScope =>
  value === 'global' || value === 'shared' || value === 'local';

/** The key and scope a chip control carries, when both are present and valid. */
export function settingScopeTarget(element: Element): { key: string; scope: SettingScope } | undefined {
  const { settingKey, settingScope } = (element as HTMLElement).dataset;
  return settingKey && isScope(settingScope) ? { key: settingKey, scope: settingScope } : undefined;
}

/**
 * Wire every settings scope chip under `root`: its menu's scope choices and Reset, and the inline
 * Reset beside an overridden value. Production settings views pass their save handlers
 * (HS2-KGAA88); the UX demo passes fixture state.
 */
export function wireSettingScopeControls(root: HTMLElement, bindings: SettingScopeBindings): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'click', SETTINGS_SCOPE_ACTIONS.moveSettingScope.selector, (_event, target) => {
      const choice = settingScopeTarget(target);
      if (choice) bindings.move(choice.key, choice.scope);
    }),
  );
  lifetime.add(
    delegate(root, 'click', SETTINGS_SCOPE_ACTIONS.resetSettingScope.selector, (_event, target) => {
      const choice = settingScopeTarget(target);
      if (choice) bindings.reset(choice.key, choice.scope);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
