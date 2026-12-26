import { closePopupMenu, type PopupMenuElement } from '@kerfjs/ui/popup-menu';
import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { popupMenuTrigger } from '../context-menu-position';
import {
  nextWorkspaceSort,
  type WorkspaceSort,
  type WorkspaceSortDirection,
  type WorkspaceViewMode,
} from './workspace-controls';

/**
 * Side effects for the WorkspaceHeader sort menu and its narrow-width overflow menu (HS2-AAX2B5).
 * Production passes the workspace preferences and ticket operations; the UX demo passes fixture
 * callbacks, so both resolve the same sort cycling and overflow actions.
 */
export interface WorkspaceHeaderActionBindings {
  /** The current sort, read when a sort choice arrives so a repeated choice flips direction. */
  readonly currentSort: () => { sort: WorkspaceSort; direction: WorkspaceSortDirection };
  readonly sort: (next: { sort: WorkspaceSort; direction: WorkspaceSortDirection }) => void;
  readonly toggleSelectedUpNext: () => void;
  /** Open the selected tickets' actions menu anchored below `anchor`. */
  readonly openSelectedTicketActions: (anchor: HTMLElement) => void;
  readonly openSearch: () => void;
  readonly openGuidanceRecommendations?: () => void;
  readonly openGuidanceUpdates?: () => void;
  readonly setViewMode: (mode: WorkspaceViewMode) => void;
}

/** Wire the sort menu and overflow menu of every WorkspaceHeader or WorkspaceControls under `root`. */
export function wireWorkspaceHeaderActions(root: HTMLElement, bindings: WorkspaceHeaderActionBindings): () => void {
  const lifetime = createScope();
  const sortBy = (choice: WorkspaceSort) => {
    const current = bindings.currentSort();
    bindings.sort(nextWorkspaceSort(current.sort, current.direction, choice));
  };
  lifetime.add(
    // One public `kui-menu-select` command for the toolbar/rail sort menu and the narrow More menu
    // (HS2-BV9PCH). Their sort rows are radio items, which report the checked row too, so choosing
    // the current sort again reverses its direction.
    delegate(root, 'kui-menu-select', '[data-workspace-sort-menu], [data-workspace-overflow]', (event, menu) => {
      const item = (event as CustomEvent<{ item: HTMLElement }>).detail.item,
        { workspaceOverflowAction: action, viewMode, workspaceSort } = item.dataset;
      // A host update can replace the menu before Kerf's post-event close runs (HS2-2055AY).
      closePopupMenu(event.target as PopupMenuElement);
      if (workspaceSort) sortBy(workspaceSort as WorkspaceSort);
      else if (action === 'toggle-selected-up-next') bindings.toggleSelectedUpNext();
      // The chosen entry closes with its menu; anchor to the More Workspace Controls button (HS2-2EHATQ).
      else if (action === 'open-selected-ticket-actions')
        bindings.openSelectedTicketActions(popupMenuTrigger(menu) ?? item);
      else if (action === 'open-workspace-search') bindings.openSearch();
      else if (action === 'open-guidance-recommendations') bindings.openGuidanceRecommendations?.();
      else if (action === 'open-guidance-updates') bindings.openGuidanceUpdates?.();
      else if (action === 'set-view-mode' && viewMode) bindings.setViewMode(viewMode as WorkspaceViewMode);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
