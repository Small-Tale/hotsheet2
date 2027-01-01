import { signal } from 'kerfjs';

import type { TriggeredMenuState } from './context-menu-position';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from './settings-selection';

/**
 * Device-local selection of each selectable settings collection (HS2-BR75V8), keyed by project and
 * settings page, so switching projects never carries a selection across. Nothing here is persisted.
 */
export const settingsSelections = signal<Readonly<Partial<Record<string, SettingsSelection>>>>({});

/**
 * App Settings pages list things of this computer, not of one project (HS2-622N6C), so their selection
 * is kept once for the app: switching projects keeps it, and the toolbar's "…" acts on it in any tab.
 */
export const APP_SCOPED_SETTINGS_PAGES: ReadonlySet<string> = new Set(['projects', 'devices', 'notifications']);

const selectionKey = (projectId: string, page: string) =>
  `${APP_SCOPED_SETTINGS_PAGES.has(page) ? '' : projectId}\u0000${page}`;

export function settingsSelectionOf(projectId: string, page: string): SettingsSelection {
  return settingsSelections.value[selectionKey(projectId, page)] ?? EMPTY_SETTINGS_SELECTION;
}

export function setSettingsSelection(projectId: string, page: string, next: SettingsSelection): void {
  const key = selectionKey(projectId, page);
  if (settingsSelections.value[key] === next) return;
  settingsSelections.value = { ...settingsSelections.value, [key]: next };
}

/** The shell context surface (`data-context-menu`) every settings page's selection menu renders as (HS2-CK4088). */
export const SETTINGS_SELECTION_MENU_SURFACE = 'settings-selection';

/**
 * The open selection context menu of a settings page (HS2-CK4088, HS2-D66S3D): where it opened (a
 * pointer point, or the row or toolbar button it opened from), and for which project and page.
 */
export interface SettingsSelectionMenuState extends TriggeredMenuState {
  readonly projectId: string;
  readonly page: string;
}
export const settingsSelectionMenu = signal<SettingsSelectionMenuState | undefined>(undefined);

/** The open selection menu when it belongs to `page` as shown in `projectId`'s settings, else undefined. */
export function settingsSelectionMenuOf(projectId: string, page: string): SettingsSelectionMenuState | undefined {
  const menu = settingsSelectionMenu.value;
  return menu?.page === page && selectionKey(menu.projectId, page) === selectionKey(projectId, page) ? menu : undefined;
}

/**
 * The settings pages whose list is selectable, with the plural noun the workspace toolbar's "…" names
 * their selection by (HS2-D66S3D). A page joins by rendering rows `wireSettingsSelection` handles and
 * its selection menu under `SETTINGS_SELECTION_MENU_SURFACE`.
 */
export const SELECTABLE_SETTINGS_PAGES: Readonly<Partial<Record<string, string>>> = {
  groups: 'Groups',
  projects: 'Projects',
  devices: 'Devices',
  notifications: 'Channels and Rules',
  commands: 'Commands',
  ai: 'Backup Providers',
  sources: 'Sources',
  // HS2-549969: Settings › Automation's built-in and own rules.
  automation: 'Rules',
  // HS2-S0AC2V: Milestones selects one card, which also fills the inspector.
  milestones: 'Milestone',
  // HS2-0HST1D, HS2-H9ZRQM: Settings › Orchestration's Projects and Templates, whose selections exclude
  // each other; the toolbar names the one that holds a selection (orchestration-settings-selection.ts).
  orchestration: 'Projects and Templates',
  // HS2-KEMJYW: the Permissions page's recent remembered answers.
  permissions: 'Answers',
};

/**
 * A settings page's selection that another store owns, such as Milestones' inspected card (HS2-S0AC2V),
 * with the noun it goes by when that differs from the page's, as Orchestration's sections (HS2-H9ZRQM).
 */
export interface OwnedSettingsSelection {
  readonly ids: readonly string[];
  readonly noun?: string;
}

/**
 * The toolbar's view of the shown settings page's selection, or undefined for a page without one.
 * `owned` names a selection another store owns (HS2-S0AC2V, HS2-H9ZRQM).
 */
export function settingsPageSelection(
  projectId: string,
  page: string,
  owned?: OwnedSettingsSelection,
): { readonly noun: string; readonly count: number } | undefined {
  const noun = SELECTABLE_SETTINGS_PAGES[page];
  if (!noun) return undefined;
  return { noun: owned?.noun ?? noun, count: (owned?.ids ?? settingsSelectionOf(projectId, page).ids).length };
}

/** Clear every selection and the open menu. */
export function resetSettingsSelections(): void {
  settingsSelections.value = {};
  settingsSelectionMenu.value = undefined;
}
