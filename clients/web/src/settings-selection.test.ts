import { describe, expect, it } from 'vitest';

import {
  EMPTY_SETTINGS_SELECTION,
  pruneSettingsSelection,
  selectSettingsItem,
  settingsContextSelection,
  settingsFocusSuccessor,
} from './settings-selection';

const items = ['a', 'b', 'c', 'd', 'e'];
const plain = { shiftKey: false, metaKey: false, ctrlKey: false };
const cmd = { ...plain, metaKey: true };
const ctrl = { ...plain, ctrlKey: true };
const shift = { ...plain, shiftKey: true };

describe('settings selection (HS2-BR75V8)', () => {
  it('replaces on a plain click, toggles with Cmd on Apple and Ctrl elsewhere, and extends with Shift', () => {
    let selection = selectSettingsItem(EMPTY_SETTINGS_SELECTION, items, 'b', plain, true);
    expect(selection).toEqual({ ids: ['b'], anchor: 'b' });
    selection = selectSettingsItem(selection, items, 'd', cmd, true);
    expect(selection).toEqual({ ids: ['b', 'd'], anchor: 'd' });
    // Ctrl does not toggle on Apple platforms; it replaces.
    expect(selectSettingsItem(selection, items, 'a', ctrl, true)).toEqual({ ids: ['a'], anchor: 'a' });
    expect(selectSettingsItem(selection, items, 'a', ctrl, false)).toEqual({ ids: ['a', 'b', 'd'], anchor: 'a' });
    // Toggling a selected row removes it.
    selection = selectSettingsItem(selection, items, 'b', cmd, true);
    expect(selection.ids).toEqual(['d']);
    // Shift ranges from the anchor and keeps it, so a second Shift click pivots on the same row.
    selection = selectSettingsItem({ ids: ['b'], anchor: 'b' }, items, 'e', shift, true);
    expect(selection).toEqual({ ids: ['b', 'c', 'd', 'e'], anchor: 'b' });
    selection = selectSettingsItem(selection, items, 'a', shift, true);
    expect(selection).toEqual({ ids: ['a', 'b'], anchor: 'b' });
  });

  it('keeps ids a filter hides through a toggle, but not through a plain click or Shift range (HS2-KEMJYW)', () => {
    const shown = ['b', 'c', 'd'],
      across = { ids: ['a', 'b', 'e'], anchor: 'b' };
    expect(selectSettingsItem(across, shown, 'c', cmd, true)).toEqual({ ids: ['b', 'c', 'a', 'e'], anchor: 'c' });
    expect(selectSettingsItem(across, shown, 'b', cmd, true)).toEqual({ ids: ['a', 'e'], anchor: 'b' });
    expect(selectSettingsItem(across, shown, 'c', plain, true)).toEqual({ ids: ['c'], anchor: 'c' });
    expect(selectSettingsItem(across, shown, 'd', shift, true)).toEqual({ ids: ['b', 'c', 'd'], anchor: 'b' });
  });

  it('ignores a target the page does not list', () => {
    const selection = { ids: ['a'], anchor: 'a' };
    expect(selectSettingsItem(selection, items, 'gone', plain, true)).toBe(selection);
    expect(settingsContextSelection(selection, items, 'gone')).toBe(selection);
  });

  it('keeps the selection for a menu opened on a selected row, else selects just that row', () => {
    const selection = { ids: ['a', 'c'], anchor: 'c' };
    expect(settingsContextSelection(selection, items, 'a')).toBe(selection);
    expect(settingsContextSelection(selection, items, 'b')).toEqual({ ids: ['b'], anchor: 'b' });
    expect(settingsContextSelection(EMPTY_SETTINGS_SELECTION, items, 'e')).toEqual({ ids: ['e'], anchor: 'e' });
  });

  it('prunes ids and the anchor a refresh removed, in display order, and keeps an unchanged selection', () => {
    const selection = { ids: ['b', 'd'], anchor: 'd' };
    expect(pruneSettingsSelection(selection, items)).toBe(selection);
    expect(pruneSettingsSelection(selection, ['d', 'c', 'b'])).toEqual({ ids: ['d', 'b'], anchor: 'd' });
    expect(pruneSettingsSelection(selection, ['a', 'b'])).toEqual({ ids: ['b'] });
    expect(pruneSettingsSelection(selection, [])).toEqual({ ids: [] });
    // Empty, then refilled: a later click starts over.
    const emptied = pruneSettingsSelection(selection, []);
    expect(selectSettingsItem(emptied, items, 'c', shift, true)).toEqual({ ids: ['c'], anchor: 'c' });
  });
});

describe('settingsFocusSuccessor (HS2-S6DZTY)', () => {
  const before = ['a', 'b', 'c', 'd'];
  it('moves to the next remaining row, else the previous one', () => {
    expect(settingsFocusSuccessor(before, ['a', 'c', 'd'], 'b')).toBe('c');
    // The last row.
    expect(settingsFocusSuccessor(before, ['a', 'b', 'c'], 'd')).toBe('c');
    // The first row.
    expect(settingsFocusSuccessor(before, ['b', 'c', 'd'], 'a')).toBe('b');
  });
  it('skips every row removed with it (a multi-select delete or merge)', () => {
    expect(settingsFocusSuccessor(before, ['a', 'd'], 'b')).toBe('d');
    expect(settingsFocusSuccessor(before, ['a'], 'c')).toBe('a');
    // A merge keeps its destination: focus lands there when it is the nearest remaining row.
    expect(settingsFocusSuccessor(before, ['c'], 'a')).toBe('c');
  });
  it('keeps a still-listed row, falls back to the first row for an unknown one, and has none when empty', () => {
    expect(settingsFocusSuccessor(before, before, 'c')).toBe('c');
    expect(settingsFocusSuccessor(before, ['x', 'y'], 'z')).toBe('x');
    expect(settingsFocusSuccessor(['a'], [], 'a')).toBeUndefined();
    expect(settingsFocusSuccessor([], [], 'a')).toBeUndefined();
  });
});
