import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { TriggeredMenuState } from '../context-menu-position';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import { wireSettingsSelection } from './settings-selection-interactions';

/**
 * HS2-BR75V8, HS2-CK4088, HS2-D66S3D: the shared wiring of selectable settings lists. Rows select by
 * click (Cmd/Ctrl toggles, Shift extends), double-click opens, right-click and the keyboard menu key
 * open the selection menu (selecting an unselected row first), and the workspace toolbar's "…" and its
 * overflow entry open it below themselves only while something is selected.
 */
let root: HTMLElement, dispose: () => void;
let selection: SettingsSelection;
let menus: { page: string; at: TriggeredMenuState }[];
let opened: string[];
let page: string | undefined;

const row = (id: string) => root.querySelector<HTMLElement>(`[data-settings-item-id="${id}"]`)!;
const click = (target: HTMLElement, init: MouseEventInit = {}) =>
  target.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, ...init }));

beforeEach(() => {
  root = document.createElement('div');
  root.innerHTML = `
    ${['a', 'b', 'c', 'd']
      .map(
        (id) =>
          `<button type="button" data-action="select-settings-item" data-settings-selectable="true" data-settings-page="groups" data-settings-item-id="${id}"><span>${id}</span></button>`,
      )
      .join('')}
    <button type="button" data-action="open-settings-selection-actions" id="toolbar-more"></button>
    <div data-workspace-overflow="true"><div role="menuitem" data-workspace-overflow-action="open-settings-selection-actions" id="overflow-item"></div></div>`;
  document.body.append(root);
  selection = EMPTY_SETTINGS_SELECTION;
  menus = [];
  opened = [];
  page = 'groups';
  dispose = wireSettingsSelection(root, {
    items: () => ['a', 'b', 'c', 'd'],
    selection: () => selection,
    select: (_page, next) => {
      selection = next;
    },
    openMenu: (menuPage, at) => {
      menus.push({ page: menuPage, at });
    },
    currentPage: () => page,
    open: (openPage, id) => {
      opened.push(`${openPage}:${id}`);
    },
  });
});
afterEach(() => {
  dispose();
  root.remove();
});

describe('wireSettingsSelection', () => {
  it('selects with a click, toggles with Cmd or Ctrl, and extends a range with Shift', () => {
    click(row('b').querySelector('span')!);
    expect(selection.ids).toEqual(['b']);
    // jsdom reports a non-Apple platform, so Ctrl toggles here.
    click(row('d'), { ctrlKey: true });
    expect(selection.ids).toEqual(['b', 'd']);
    click(row('b'), { ctrlKey: true });
    expect(selection.ids).toEqual(['d']);
    // The anchor follows the last toggled row (b), so Shift ranges from there.
    click(row('a'), { shiftKey: true });
    expect(selection.ids).toEqual(['a', 'b']);
    click(row('d'), { shiftKey: true });
    expect(selection.ids).toEqual(['b', 'c', 'd']);
    click(row('c'));
    expect(selection.ids).toEqual(['c']);
    expect(menus).toEqual([]);
  });

  it('opens an item on double-click', () => {
    row('c').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(opened).toEqual(['groups:c']);
  });

  it('keeps the selection for a right-click on a selected row and selects just an unselected one', () => {
    selection = { ids: ['a', 'c'], anchor: 'c' };
    const onSelected = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 30, clientY: 40 });
    row('a').dispatchEvent(onSelected);
    expect(onSelected.defaultPrevented).toBe(true);
    expect(selection.ids).toEqual(['a', 'c']);
    expect(menus.at(-1)).toEqual({ page: 'groups', at: { x: 30, y: 40 } });
    row('b').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 6 }));
    expect(selection).toEqual({ ids: ['b'], anchor: 'b' });
    expect(menus).toHaveLength(2);
  });

  it('opens the menu from Shift+F10 and the context-menu key, anchored to the focused row', () => {
    const key = (target: HTMLElement, init: KeyboardEventInit) => {
      const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(event);
      return event;
    };
    expect(key(row('d'), { key: 'F10', shiftKey: true }).defaultPrevented).toBe(true);
    expect(selection.ids).toEqual(['d']);
    expect(menus.at(-1)?.at.trigger).toEqual({ element: row('d'), placement: 'bottom-start' });
    expect(key(row('a'), { key: 'ContextMenu' }).defaultPrevented).toBe(true);
    expect(selection.ids).toEqual(['a']);
    // Other keys are left alone.
    expect(key(row('a'), { key: 'F10' }).defaultPrevented).toBe(false);
    expect(menus).toHaveLength(2);
  });

  it('opens the menu from the toolbar "…" and its overflow entry only with a selection on a selectable page', () => {
    const more = root.querySelector<HTMLElement>('#toolbar-more')!,
      item = root.querySelector<HTMLElement>('#overflow-item')!,
      overflow = () =>
        root
          .querySelector('[data-workspace-overflow]')!
          .dispatchEvent(new CustomEvent('kui-menu-select', { bubbles: true, detail: { item } }));
    click(more);
    overflow();
    expect(menus).toEqual([]);
    selection = { ids: ['b'], anchor: 'b' };
    click(more);
    expect(menus.at(-1)).toMatchObject({ page: 'groups', at: { trigger: { element: more, placement: 'bottom-end' } } });
    overflow();
    expect(menus.at(-1)).toMatchObject({ page: 'groups', at: { trigger: { element: item } } });
    // Another overflow choice, or a page without a selectable list, opens nothing.
    item.dataset.workspaceOverflowAction = 'open-workspace-search';
    overflow();
    page = undefined;
    click(more);
    expect(menus).toHaveLength(2);
  });
});
