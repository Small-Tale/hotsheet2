import type { IconNode } from 'lucide';

import type { ConfirmationOptions } from './confirmation';
import { minimizedProjectDescription, type MinimizedProjectIdentity } from './project-minimization';

/**
 * Minimized dialogs (HS2-3JR0ZH). Several dialog kinds can be minimized into the one Minimized
 * Tickets control (`components/minimized-tickets-control.tsx`): ticket readers (HS2-Q8WF64) and the
 * new-ticket composer. Each kind keeps its own records, drafts, and persistence and implements
 * `MinimizedDialogKind`; the shared controller (`features/minimized-dialogs.ts`) merges their items
 * per project tab, routes Restore, Restore All, and Close All, and asks before Close All discards a
 * draft. `docs/06-clients.md` §6.4.6 lists the steps for nominating another dialog.
 */

/** The Lucide icon a minimized item leads with in the control's menu. */
export interface MinimizedDialogIcon {
  icon: IconNode;
  name: string;
}

/** One minimized dialog as the Minimized control lists it. */
export interface MinimizedDialogItem {
  /** Unique across every kind; Restore names the item by it. */
  id: string;
  /** The kind id of the `MinimizedDialogKind` that owns the item. */
  kind: string;
  /** The primary name, such as a reader's "HS2-ABC123" or "New ticket: Title". */
  label: string;
  /**
   * Secondary text, such as a reader's ticket title: the control's menu shows it as the row's
   * second line (Kerf PopupMenu `description`, HS2-E7AR4S), and the full name follows the label with it.
   */
  description?: string;
  /** The short name the single-item button's tooltip uses: "Restore <shortLabel>". */
  shortLabel: string;
  icon: MinimizedDialogIcon;
  /** The draft indicator, such as "Unsent note", when closing the item would lose a draft. */
  draft?: string;
  /** When it was minimized; the control lists items oldest first. */
  minimizedAt: number;
  /** Close All leaves it listed: an AI prompt can only be answered, never closed here (HS2-Y1MACR). */
  keepOnCloseAll?: boolean;
  /**
   * The project the item belongs to. An app-scope kind (AI prompts) sets it from its own record; the
   * cross-project list stamps it on tab-scope items from the tab that holds them (HS2-G5AD9Z).
   * Absent for a request that names no open project, such as a machine-scope permission (HS2-VA5MGY).
   */
  projectId?: string;
}

/**
 * A dialog kind that can be minimized (HS2-3JR0ZH). A kind owns its records and their storage and
 * answers for one project tab at a time; the shared controller never reads a kind's records.
 */
export interface MinimizedDialogKind {
  /** A stable id, such as `ticket-reader` or `new-ticket`. */
  readonly kind: string;
  /**
   * `tab` (the default): items belong to one project tab and restore on that tab's page. `app`: items
   * belong to the whole app, every tab lists the same ones, and they restore on any page (AI prompts,
   * HS2-Y1MACR); the cross-project list shows them once, under their own project (HS2-G5AD9Z).
   */
  readonly scope?: 'tab' | 'app';
  /** The project tab's minimized items of this kind, each with its draft indicator. */
  items(tabProjectId: string): readonly MinimizedDialogItem[];
  /** Reopen these items, oldest first, so the last one is on top; `false` when none reopened. */
  restore(ids: readonly string[]): Promise<boolean>;
  /** Close these items and discard their drafts; the caller has already confirmed. */
  discard(ids: readonly string[]): void;
  /** Closing project tabs drops the items that belong to them (HS2-BSSWGV teardown). */
  dispose(projectIds: readonly string[]): void;
}

/** An item's full name: its label, then its description when it has one ("HS2-ABC123 Title"). */
export function minimizedItemName(item: Pick<MinimizedDialogItem, 'label' | 'description'>): string {
  return item.description ? `${item.label} ${item.description}` : item.label;
}

/**
 * What a described menu row announces after its name: the description, then the draft indicator
 * the row shows as a trailing badge (HS2-E7AR4S), or `undefined` when the description alone says it.
 */
export function minimizedItemAccessibleDescription(
  item: Pick<MinimizedDialogItem, 'description' | 'draft'>,
): string | undefined {
  return item.description && item.draft ? `${item.description}, ${item.draft}` : undefined;
}

/** Every kind's minimized items of one project tab, oldest first (ties keep kind order). */
export function minimizedItemsForTab(
  kinds: readonly MinimizedDialogKind[],
  tabProjectId: string,
): MinimizedDialogItem[] {
  return oldestFirst(kinds.flatMap((kind) => kind.items(tabProjectId)));
}

/** Items oldest first; equal timestamps keep their input order. */
function oldestFirst(items: readonly MinimizedDialogItem[]): MinimizedDialogItem[] {
  return items
    .map((item, index) => ({ item, index }))
    .sort((a, b) => a.item.minimizedAt - b.item.minimizedAt || a.index - b.index)
    .map(({ item }) => item);
}

/** An open project as the cross-project Minimized menu heads its group (HS2-G5AD9Z). */
export interface MinimizedProjectHeading {
  id: string;
  /** The group heading: the project's name, disambiguated when another open project shares it. */
  label: string;
}

/**
 * The open projects' group headings in tab order: each project's name, with its host or path when
 * another open project shares the name, as the Restore Project menu tells them apart (HS2-2609BW).
 */
export function minimizedProjectHeadings(projects: readonly MinimizedProjectIdentity[]): MinimizedProjectHeading[] {
  return projects.map((project) => {
    const description = minimizedProjectDescription(project, projects);
    return { id: project.id, label: description ? `${project.name} (${description})` : project.name };
  });
}

/** One project's minimized items in the cross-project Minimized menu, oldest first. */
export interface MinimizedProjectGroup {
  /** The owning project, or absent for the group of items that name no open project. */
  projectId?: string;
  label: string;
  items: MinimizedDialogItem[];
}

/** The heading of the cross-project group for items that name no open project (HS2-G5AD9Z). */
export const MINIMIZED_OTHER_GROUP_LABEL = 'Other';

/**
 * Every open project's minimized items for the cross-project pages (HS2-G5AD9Z): one group per
 * project in tab order, each oldest first, empty projects left out. Tab-scope items take the
 * project of the tab that holds them; app-scope items (AI prompts), which every tab lists, appear
 * once under their own project, or under Other when that project is not open.
 */
export function minimizedItemsAcrossProjects(
  kinds: readonly MinimizedDialogKind[],
  projects: readonly MinimizedProjectHeading[],
): MinimizedProjectGroup[] {
  const tabKinds = kinds.filter((kind) => kind.scope !== 'app'),
    // App-scope kinds ignore the tab id: every tab lists the same items.
    appItems = minimizedItemsForTab(
      kinds.filter((kind) => kind.scope === 'app'),
      projects[0]?.id ?? '',
    ),
    open = new Set(projects.map((project) => project.id));
  const groups: MinimizedProjectGroup[] = projects.map((project) => ({
    projectId: project.id,
    label: project.label,
    items: oldestFirst([
      ...tabKinds.flatMap((kind) => kind.items(project.id).map((item) => ({ ...item, projectId: project.id }))),
      ...appItems.filter((item) => item.projectId === project.id),
    ]),
  }));
  const other = appItems.filter((item) => item.projectId === undefined || !open.has(item.projectId));
  if (other.length > 0) groups.push({ label: MINIMIZED_OTHER_GROUP_LABEL, items: other });
  return groups.filter((group) => group.items.length > 0);
}

/**
 * The ids each kind restores for Restore All, ordered so the most recently minimized item ends on
 * top: a kind whose newest item is older restores first.
 */
export function restoreAllPlan(items: readonly MinimizedDialogItem[]): { kind: string; ids: string[] }[] {
  const groups = new Map<string, { kind: string; ids: string[]; newest: number }>();
  for (const item of items) {
    const group = groups.get(item.kind) ?? { kind: item.kind, ids: [], newest: item.minimizedAt };
    group.ids.push(item.id);
    group.newest = Math.max(group.newest, item.minimizedAt);
    groups.set(item.kind, group);
  }
  return [...groups.values()].sort((a, b) => a.newest - b.newest).map(({ kind, ids }) => ({ kind, ids }));
}

/** The items Close All closes: every item except those that keep (HS2-Y1MACR). */
export function closableItems<T extends Pick<MinimizedDialogItem, 'keepOnCloseAll'>>(items: readonly T[]): T[] {
  return items.filter((item) => !item.keepOnCloseAll);
}

/** The question Close All asks first, or `undefined` when closing these items loses no draft. */
export function closeAllConfirmation(items: readonly MinimizedDialogItem[]): ConfirmationOptions | undefined {
  const drafted = items.filter((item) => item.draft !== undefined).length;
  if (drafted === 0) return undefined;
  return {
    title: items.length === 1 ? 'Close the minimized ticket?' : `Close ${items.length} minimized tickets?`,
    message:
      items.length === 1
        ? 'It has unsent text that will be discarded.'
        : `${drafted === 1 ? 'One of them has' : `${drafted} of them have`} unsent text that will be discarded.`,
    confirmLabel: 'Close All',
    tone: 'danger',
  };
}

/** Read a kind's stored records, or none when storage is unavailable or the value is malformed. */
export function loadMinimizedRecords<T>(
  storage: Pick<Storage, 'getItem'> | undefined,
  key: string,
  parse: (raw: string | null | undefined) => T[],
): T[] {
  try {
    return parse(storage?.getItem(key));
  } catch {
    return [];
  }
}

/** Store a kind's records, removing the key once the list is empty. */
export function saveMinimizedRecords<T>(
  storage: Pick<Storage, 'setItem' | 'removeItem'> | undefined,
  key: string,
  list: readonly T[],
  serialize: (list: readonly T[]) => string,
): void {
  try {
    if (list.length === 0) storage?.removeItem(key);
    else storage?.setItem(key, serialize(list));
  } catch {
    // Storage may be unavailable (private mode, quota); the list still lives for this session.
  }
}
