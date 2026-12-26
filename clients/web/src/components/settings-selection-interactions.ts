import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import {
  contextMenuAnchor,
  menuTriggerAnchor,
  popupMenuTrigger,
  type TriggeredMenuState,
} from '../context-menu-position';
import { SETTINGS_SELECTION_ACTIONS, SETTINGS_SELECTION_TARGETS } from '../interaction-attrs/settings-selection';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import {
  selectSettingsItem,
  settingsContextSelection,
  settingsFocusSuccessor,
  type SettingsSelection,
} from '../settings-selection';

/**
 * HS2-S6DZTY: whether focus has fallen out of every control, so restoring it to a row moves nothing a
 * person placed. A removed focused row leaves focus on the document, and WebKit, which never focuses a
 * clicked button, keeps it on the work area or its focus owner, whose ring then outlines the whole
 * pane (the same targets HS2-8N4ZCZ treats as not a person's control).
 */
export function settingsFocusLost(active: Element | null): boolean {
  return (
    !active ||
    !active.isConnected ||
    active === document.body ||
    active === document.documentElement ||
    active.matches('[data-work-area-focus-owner], .app-shell__work-area')
  );
}

/** The row a person last acted on in a selectable list, with the page's ids at that moment. */
interface TrackedRow {
  page: string;
  id: string;
  element: HTMLElement;
  ids: readonly string[];
}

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
  // HS2-S6DZTY: when a delete or merge removes the row a person was on and focus falls out of every
  // control, focus moves to the nearest remaining row (next, else previous); with no row left it leaves
  // the work area, so no pane-wide ring stands in for the row. The observer runs only while a row is
  // tracked, and each mutation batch costs one connected-and-same-id check until the row goes.
  let tracked: TrackedRow | undefined;
  const rowElement = (page: string, id: string) =>
    [...root.querySelectorAll<HTMLElement>(SETTINGS_SELECTION_TARGETS.item.selector)].find(
      (element) => element.dataset.settingsPage === page && element.dataset.settingsItemId === id,
    );
  const removed = new MutationObserver(() => {
    if (!tracked) return;
    const { page, id, element, ids } = tracked;
    if (element.isConnected && element.dataset.settingsItemId === id) return;
    const after = bindings.items(page),
      successor = settingsFocusSuccessor(ids, after, id),
      next = successor === undefined ? undefined : rowElement(page, successor);
    // A re-render that kept the row (a new node for the same id) only retargets the tracking.
    if (successor === id) {
      if (next) track(page, id, next);
      else untrack();
      return;
    }
    // A list not yet rendered with its new ids waits for the next batch.
    if (successor !== undefined && !next) return;
    const active = document.activeElement;
    if (!settingsFocusLost(active)) {
      untrack();
      return;
    }
    if (next) {
      next.focus();
      track(page, successor!, next);
    } else {
      if (active instanceof HTMLElement && active !== document.body) active.blur();
      untrack();
    }
  });
  function track(page: string, id: string, element: HTMLElement): void {
    if (!tracked) removed.observe(root, { childList: true, subtree: true });
    tracked = { page, id, element, ids: bindings.items(page) };
  }
  function untrack(): void {
    tracked = undefined;
    removed.disconnect();
  }
  const trackRow = (target: Element) => {
    const row = target.closest<HTMLElement>(SETTINGS_SELECTION_TARGETS.item.selector),
      item = row && itemOf(row);
    if (row && item) track(item.page, item.id, row);
  };
  lifetime.add(() => {
    untrack();
  });
  for (const type of ['click', 'contextmenu', 'focusin'] as const)
    lifetime.add(
      delegate(root, type, SETTINGS_SELECTION_TARGETS.item.selector, (_event, target) => {
        trackRow(target);
      }),
    );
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
  // The workspace toolbar's "…" and, at narrow widths, its overflow menu's entry (HS2-D66S3D). A modal
  // surface's own "…" names its page in `data-settings-selection-page` (HS2-KEMJYW).
  const openFromToolbar = (anchor: HTMLElement) => {
    const page = anchor.dataset.settingsSelectionPage ?? bindings.currentPage();
    if (page && bindings.selection(page).ids.length > 0) bindings.openMenu(page, menuTriggerAnchor(anchor));
  };
  lifetime.add(
    delegate(root, 'click', SETTINGS_SELECTION_ACTIONS.openSettingsSelectionActions.selector, (_event, target) => {
      openFromToolbar(target as HTMLElement);
    }),
  );
  lifetime.add(
    delegate(root, 'kui-menu-select', '[data-workspace-overflow]', (event, overflow) => {
      const item = (event as CustomEvent<{ item?: HTMLElement }>).detail.item;
      // The chosen entry closes with its menu, so the selection menu anchors to the More Workspace
      // Controls button instead of the entry's empty box at the window's corner (HS2-2EHATQ).
      if (item?.dataset.workspaceOverflowAction === 'open-settings-selection-actions')
        openFromToolbar(popupMenuTrigger(overflow) ?? item);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
