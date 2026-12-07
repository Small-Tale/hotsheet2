/**
 * The remembered order of the whole project tab strip, local and remote tabs together (HS2-NRBWGF).
 *
 * `hotsheet.open-projects` lists only local roots, because it is also the list of projects to reopen,
 * and remote tabs come from this machine's registry in its own saved order. Ranked separately, every
 * remote tab sorted after every local one on reload, so a strip the user had mixed by dragging came
 * back regrouped. A drag now also saves this combined order (local roots and remote project ids), and
 * startup ranks both kinds of tab by it, falling back to the old ranks for a tab it does not name.
 */

import { parseRemoteProjectId } from './remote-projects/identity';
import { remotePlaceholderProjectId } from './remote-projects/reconnect';
import { reorderTabs, type TabDropPosition } from './tab-order';

export const PROJECT_TAB_ORDER_KEY = 'hotsheet.project-tab-order.v1';

/** A still-opening remembered local root's tab id (HS2-2BEJXD); never a project id. */
export const PENDING_PROJECT_TAB_PREFIX = 'pending:';

/** The saved combined order, or empty when none was saved or it cannot be read. */
export function loadProjectTabOrder(storage: Pick<Storage, 'getItem'>): string[] {
  try {
    const value: unknown = JSON.parse(storage.getItem(PROJECT_TAB_ORDER_KEY) ?? '[]');
    return Array.isArray(value)
      ? [...new Set(value.filter((item): item is string => typeof item === 'string' && item !== ''))]
      : [];
  } catch {
    return [];
  }
}

export function saveProjectTabOrder(storage: Pick<Storage, 'setItem'>, keys: readonly string[]): void {
  try {
    storage.setItem(PROJECT_TAB_ORDER_KEY, JSON.stringify([...new Set(keys)]));
  } catch {
    // Storage can be full or blocked; the strip still works with the fallback order.
  }
}

/**
 * A rank function over the saved order: a key it names ranks by its position; any other key ranks
 * after all of them by its `fallback` (its old local index, or a remote tab's registry rank), so the
 * two fallback spaces keep their relative order.
 */
export function projectTabRanks(order: readonly string[]): (key: string, fallback: number) => number {
  const position = new Map(order.map((key, index) => [key, index]));
  return (key, fallback) => position.get(key) ?? order.length + fallback;
}

/**
 * The remembered roots that still need a pending tab (HS2-YK0PAN): a root whose project already
 * registered shows only its real tab. Restore registers the opened project before it settles the
 * root, so without this both tabs drew for that moment, two tabs with the same name.
 */
export function pendingRestoreRoots(pending: readonly string[], registeredRoots: readonly string[]): string[] {
  const registered = new Set(registeredRoots);
  return pending.filter((root) => !registered.has(root));
}

/**
 * The strip-order key of a project-strip tab (HS2-76EZFJ): a still-opening local root by its root, a
 * not-yet-open remote placeholder by the project id it will open as, and a registered project by its
 * root (local) or id (remote), the same keys `currentProjectTabOrder` lists and the saved order uses.
 * Any other tab (a restore failure) has none and is not reordered.
 */
export function projectStripOrderKey(
  tabId: string,
  projects: ReadonlyArray<{ id: string; root: string }>,
): string | undefined {
  if (tabId.startsWith(PENDING_PROJECT_TAB_PREFIX)) return tabId.slice(PENDING_PROJECT_TAB_PREFIX.length) || undefined;
  const placeholder = remotePlaceholderProjectId(tabId);
  if (placeholder !== undefined) return placeholder || undefined;
  const project = projects.find((item) => item.id === tabId);
  if (!project) return undefined;
  return parseRemoteProjectId(project.root) ? project.id : project.root;
}

/**
 * One project-strip drag over the whole shown order (HS2-76EZFJ): opened tabs, still-opening local
 * roots and not-yet-open remote placeholders move alike. Returns the new order, or `undefined` when
 * either tab is not in the strip order or nothing moved. Every tab is then re-ranked by its index in
 * the result, so a placeholder keeps the new place while it waits and when it opens.
 */
export function reorderProjectStrip(
  order: readonly string[],
  sourceKey: string | undefined,
  targetKey: string | undefined,
  position: TabDropPosition,
): string[] | undefined {
  if (sourceKey === undefined || targetKey === undefined || sourceKey === targetKey) return undefined;
  if (!order.includes(sourceKey) || !order.includes(targetKey)) return undefined;
  const next = reorderTabs(order, (key) => key, sourceKey, targetKey, position);
  return next.every((key, index) => key === order[index]) ? undefined : next;
}
