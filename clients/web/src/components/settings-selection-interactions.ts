import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { contextMenuAnchor, menuTriggerAnchor, type TriggeredMenuState } from '../context-menu-position';
import { SETTINGS_SELECTION_ACTIONS, SETTINGS_SELECTION_TARGETS } from '../interaction-attrs/settings-selection';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import { selectSettingsItem, settingsContextSelection, type SettingsSelection } from '../settings-selection';

/** What a selectable settings collection does for each gesture (HS2-BR75V8, HS2-CK4088, HS2-D66S3D). */
export interface SettingsSelectionBindings {
  /** The page's selectable ids, in display order. */
  items(page: string): readonly string[];
  selection(page: string): SettingsSelection;
  select(page: string, next: SettingsSelection): void;
  /** Open the page's selection menu at a pointer point, or anchored to the row or button it came from. */
  openMenu(page: string, at: TriggeredMenuState): void;
  /** The shown settings page whose selection the workspace toolbar's "…" acts on, if any. */
  currentPage(): string | undefined;
  /** Double-click opens one item (Kerf "Lists and selection"). */
  open?(page: string, id: string): void;
}

/** The page and id a selectable row carries. */
function itemOf(target: Element): { page: string; id: string } | undefined {
  const row = target.closest<HTMLElement>(SETTINGS_SELECTION_TARGETS.item.selector),
    page = row?.dataset.settingsPage,
    id = row?.dataset.settingsItemId;
  return page && id ? { page, id } : undefined;
}

/**
 * Wire every selectable settings collection under `root`: a click selects (Cmd/Ctrl toggles, Shift
 * extends), a double-click opens, and right-click, Shift+F10, or the context-menu key opens the page's
 * selection menu on the row, selecting just that row first when it was not selected. The workspace
 * toolbar's "…" opens the same menu below itself. Shared by the app and the UX demos; returns a disposer.
 */
export function wireSettingsSelection(root: HTMLElement, bindings: SettingsSelectionBindings): () => void {
  const lifetime = createScope();
  const contextSelect = (page: string, id: string) => {
    const next = settingsContextSelection(bindings.selection(page), bindings.items(page), id);
    bindings.select(page, next);
    return next.ids.length > 0;
  };
  lifetime.add(
    delegate(root, 'click', SETTINGS_SELECTION_ACTIONS.selectSettingsItem.selector, (event, target) => {
      const item = itemOf(target);
      if (!item) return;
      const mouse = event as MouseEvent;
      bindings.select(
        item.page,
        selectSettingsItem(bindings.selection(item.page), bindings.items(item.page), item.id, mouse),
      );
    }),
  );
  lifetime.add(
    delegate(root, 'dblclick', SETTINGS_SELECTION_TARGETS.item.selector, (_event, target) => {
      const item = itemOf(target);
      if (item) bindings.open?.(item.page, item.id);
    }),
  );
  lifetime.add(
    delegate(root, 'contextmenu', SETTINGS_SELECTION_TARGETS.item.selector, (event, target) => {
      const item = itemOf(target);
      if (!item) return;
      event.preventDefault();
      const mouse = event as MouseEvent;
      if (contextSelect(item.page, item.id))
        bindings.openMenu(item.page, contextMenuAnchor(mouse.clientX, mouse.clientY));
    }),
  );
  // WebKit sends no keyboard `contextmenu`, so Shift+F10 and the menu key open it here (HS2-JJQNTW).
  lifetime.add(
    wireKeyboardContextMenu(root, SETTINGS_SELECTION_TARGETS.item.selector, (row, keyboard) => {
      const item = itemOf(row);
      if (!item || !contextSelect(item.page, item.id)) return false;
      bindings.openMenu(item.page, keyboardMenuTrigger(row, keyboard));
      return true;
    }),
  );
  // The workspace toolbar's "…" and, at narrow widths, its overflow menu's entry (HS2-D66S3D).
  const openFromToolbar = (anchor: HTMLElement) => {
    const page = bindings.currentPage();
    if (page && bindings.selection(page).ids.length > 0) bindings.openMenu(page, menuTriggerAnchor(anchor));
  };
  lifetime.add(
    delegate(root, 'click', SETTINGS_SELECTION_ACTIONS.openSettingsSelectionActions.selector, (_event, target) => {
      openFromToolbar(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(root, 'kui-menu-select', '[data-workspace-overflow]', (event) => {
      const item = (event as CustomEvent<{ item?: HTMLElement }>).detail.item;
      if (item?.dataset.workspaceOverflowAction === 'open-settings-selection-actions') openFromToolbar(item);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
