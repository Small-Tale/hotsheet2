import type { Signal } from 'kerfjs';

import type { Confirm } from '../confirmation';
import {
  closableItems,
  closeAllConfirmation,
  type MinimizedDialogItem,
  type MinimizedDialogKind,
  minimizedItemsAcrossProjects,
  minimizedItemsForTab,
  type MinimizedProjectGroup,
  type MinimizedProjectHeading,
  restoreAllPlan,
} from '../minimized-dialogs';
import { MINIMIZED_TICKETS_CONTROL_SELECTOR } from '../reader-minimize-motion';

/** Focus follows a minimized dialog into the Minimized control, unless something else took it. */
export function focusMinimizedControl() {
  if (typeof document === 'undefined') return;
  const active = document.activeElement;
  if (active && active !== document.body && active.isConnected) return;
  const control = document.querySelector<HTMLElement>(MINIMIZED_TICKETS_CONTROL_SELECTOR),
    button = control?.matches('button') ? control : control?.querySelector<HTMLElement>('button');
  button?.focus({ preventScroll: true });
}

/** Run once the next two frames have painted (after a dialog opened or closed). */
export function nextFrames(run: () => void) {
  if (typeof requestAnimationFrame === 'function')
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        run();
      }),
    );
  else queueMicrotask(run);
}

export interface MinimizedDialogsDependencies {
  /** Every minimizable dialog kind, in the order equal timestamps list them. */
  kinds: readonly MinimizedDialogKind[];
  selectedProjectId: Signal<string>;
  confirm: Confirm;
  /** Open the several-item menu for a keyboard restore; absent where no menu renders. */
  openMinimizedMenu?: () => void;
  /**
   * A cross-project page (Workspace Grid, Stats, Systems) is showing, so the control lists every open
   * project's items and Restore opens the owning project first (HS2-G5AD9Z). Absent: never.
   */
  crossProject?: () => boolean;
  /** The open projects in tab order, each with its group heading, read reactively. */
  projects?: () => readonly MinimizedProjectHeading[];
  /** Show this open project's page, resolving `false` when it cannot (it closed meanwhile). */
  openProject?: (projectId: string) => Promise<boolean>;
}

/**
 * The Minimized control's commands across every minimized dialog kind (HS2-3JR0ZH): on a project
 * page it lists the current tab's items oldest first (on a cross-project page, every open project's,
 * HS2-G5AD9Z), restores one or all, and closes all after asking when
 * a draft would be lost. Each kind keeps minimizing itself; this only routes by item id and kind.
 */
export function createMinimizedDialogs({
  kinds,
  selectedProjectId,
  confirm,
  openMinimizedMenu,
  crossProject = () => false,
  projects = () => [],
  openProject = () => Promise.resolve(false),
}: MinimizedDialogsDependencies) {
  const kindById = new Map(kinds.map((kind) => [kind.kind, kind]));

  function items(): MinimizedDialogItem[] {
    return minimizedItemsForTab(kinds, selectedProjectId.value);
  }

  /** Every open project's items, grouped by project, for the cross-project pages (HS2-G5AD9Z). */
  function groups(): MinimizedProjectGroup[] {
    return minimizedItemsAcrossProjects(kinds, projects());
  }

  /** The items the control lists on the page that is showing. */
  function listed(): MinimizedDialogItem[] {
    return crossProject() ? groups().flatMap((group) => group.items) : items();
  }

  /**
   * Restore one listed item. On a cross-project page a tab-scope item opens its project's page first
   * and restores there, as if minimized on that tab; an app-scope item (an AI prompt) restores in place.
   */
  async function restore(id: string): Promise<boolean> {
    const item = listed().find((candidate) => candidate.id === id),
      kind = item ? kindById.get(item.kind) : undefined;
    if (!item || !kind) return false;
    if (crossProject() && kind.scope !== 'app') {
      if (!item.projectId || !(await openProject(item.projectId))) return false;
      // The project page now lists its own items; the item may have gone while the page opened.
      if (!items().some((candidate) => candidate.id === id)) return false;
    }
    return kind.restore([id]);
  }

  /** Restore every item of the tab; the most recently minimized ends on top. Project pages only:
   * one page cannot show several projects' dialogs, so cross-project pages offer no Restore All. */
  async function restoreAll(): Promise<boolean> {
    if (crossProject()) return false;
    let restored = false;
    for (const { kind, ids } of restoreAllPlan(items())) {
      const owner = kindById.get(kind);
      if (owner && (await owner.restore(ids))) restored = true;
    }
    return restored;
  }

  /** Close every item of the tab, asking first only when a draft would be lost. */
  async function closeAll(): Promise<boolean> {
    // Project pages only, like Restore All (HS2-G5AD9Z).
    if (crossProject()) return false;
    const listed = closableItems(items());
    if (listed.length === 0) return false;
    const question = closeAllConfirmation(listed);
    if (question && !(await confirm(question))) return false;
    // Items minimized while the question was open stay minimized.
    for (const kind of kinds) {
      const ids = listed.filter((item) => item.kind === kind.kind).map((item) => item.id);
      if (ids.length > 0) kind.discard(ids);
    }
    return true;
  }

  /** The keyboard command with no dialog to minimize: restore the only item, or list several. */
  function restoreOrList() {
    const shown = listed();
    const only = shown.at(0);
    if (shown.length === 1 && only) void restore(only.id);
    else if (shown.length > 1) openMinimizedMenu?.();
  }

  /** Closing project tabs drops every kind's items of those tabs. */
  function disposeProjects(ids: readonly string[]) {
    for (const kind of kinds) kind.dispose(ids);
  }

  return { items, groups, restore, restoreAll, closeAll, restoreOrList, disposeProjects };
}

export type MinimizedDialogsController = ReturnType<typeof createMinimizedDialogs>;
