import { applySelection, selectionGesture, type SelectionModifiers } from '@kerfjs/ui/selection';

/**
 * The multi-selection of one settings collection page (HS2-BR75V8): the selected item ids in display
 * order and the anchor a Shift range starts from. Settings pages share this model so their lists
 * select, open context menus, and feed the workspace toolbar's "…" the same way (HS2-D66S3D).
 */
export interface SettingsSelection {
  readonly ids: readonly string[];
  readonly anchor?: string;
}

export const EMPTY_SETTINGS_SELECTION: SettingsSelection = { ids: [] };

/**
 * Apply one click or key activation to a selection, the conventional desktop list model through Kerf's
 * `applySelection`: plain replaces, Cmd (Apple) or Ctrl toggles, Shift selects the range from the anchor.
 * `items` are the selectable ids in display order; a target outside them leaves the selection alone.
 * A toggle keeps selected ids outside `items` (rows a filter hides) after the shown ones.
 */
export function selectSettingsItem(
  selection: SettingsSelection,
  items: readonly string[],
  target: string,
  modifiers: SelectionModifiers,
  apple?: boolean,
): SettingsSelection {
  if (!items.includes(target)) return selection;
  const gesture = selectionGesture(modifiers, apple),
    next = applySelection({ items, selected: selection.ids, anchor: selection.anchor, target, gesture });
  // HS2-KEMJYW: a list that filters its rows (Remembered answers) keeps selected ids it does not show
  // through a Cmd/Ctrl toggle, as "keeps the rest" means; a plain click or Shift range still replaces.
  const hidden = gesture === 'toggle' ? selection.ids.filter((id) => !items.includes(id)) : [];
  return { ids: [...next.selected, ...hidden], anchor: next.anchor };
}

/**
 * The selection a context menu opened on `target` acts on (Kerf "Lists and selection"): a menu opened on
 * a selected row keeps the whole selection; one opened elsewhere selects just that row.
 */
export function settingsContextSelection(
  selection: SettingsSelection,
  items: readonly string[],
  target: string,
): SettingsSelection {
  if (selection.ids.includes(target)) return selection;
  return items.includes(target) ? { ids: [target], anchor: target } : selection;
}

/**
 * Keep only ids the page still lists, in display order, after a refresh removed or reordered items. The
 * anchor survives only while it is still listed. Returns the same object when nothing changed.
 */
export function pruneSettingsSelection(selection: SettingsSelection, items: readonly string[]): SettingsSelection {
  const kept = items.filter((id) => selection.ids.includes(id));
  const anchor = selection.anchor !== undefined && items.includes(selection.anchor) ? selection.anchor : undefined;
  if (
    kept.length === selection.ids.length &&
    kept.every((id, index) => id === selection.ids[index]) &&
    anchor === selection.anchor
  )
    return selection;
  return anchor === undefined ? { ids: kept } : { ids: kept, anchor };
}

/**
 * HS2-S6DZTY: the row focus moves to after a delete or merge removed `focused` (Kerf "Lists and
 * selection"): the nearest remaining row, the next one in the old display order, else the previous
 * one. `before` and `after` are the page's ids around the change. Returns `focused` while it is still
 * listed, the first remaining row when `focused` was never listed, and undefined when none remain.
 */
export function settingsFocusSuccessor(
  before: readonly string[],
  after: readonly string[],
  focused: string,
): string | undefined {
  const remaining = new Set(after);
  if (remaining.has(focused)) return focused;
  const index = before.indexOf(focused);
  if (index >= 0) {
    const following = before.slice(index + 1).find((item) => remaining.has(item));
    if (following !== undefined) return following;
    const preceding = before
      .slice(0, index)
      .reverse()
      .find((item) => remaining.has(item));
    if (preceding !== undefined) return preceding;
  }
  return after[0];
}
