import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { TriggeredMenuState } from '../context-menu-position';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import { settingsFocusLost, wireSettingsSelection } from './settings-selection-interactions';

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
let items: string[];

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
    <div data-workspace-overflow="true"><button type="button" aria-haspopup="menu" id="overflow-trigger"></button><div role="menuitem" data-workspace-overflow-action="open-settings-selection-actions" id="overflow-item"></div></div>`;
  document.body.append(root);
  selection = EMPTY_SETTINGS_SELECTION;
  menus = [];
  opened = [];
  page = 'groups';
  items = ['a', 'b', 'c', 'd'];
  dispose = wireSettingsSelection(root, {
    items: () => items,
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
    // HS2-2EHATQ: the entry closes with its menu, so the menu anchors to the overflow's own trigger.
    const trigger = root.querySelector<HTMLElement>('#overflow-trigger')!;
    expect(menus.at(-1)).toMatchObject({
      page: 'groups',
      at: { trigger: { element: trigger, placement: 'bottom-end' } },
    });
    // Without a rendered trigger the entry is the only box left to anchor to.
    trigger.remove();
    overflow();
    expect(menus.at(-1)).toMatchObject({ page: 'groups', at: { trigger: { element: item } } });
    // Another overflow choice, or a page without a selectable list, opens nothing.
    item.dataset.workspaceOverflowAction = 'open-workspace-search';
    overflow();
    page = undefined;
    click(more);
    expect(menus).toHaveLength(3);
  });

  it('opens a modal surface\'s own "…" for the page it names, whatever page is shown (HS2-KEMJYW)', () => {
    const own = document.createElement('button');
    own.type = 'button';
    own.dataset.action = 'open-settings-selection-actions';
    own.dataset.settingsSelectionPage = 'permission-answers';
    root.append(own);
    page = undefined;
    click(own);
    expect(menus).toEqual([]);
    selection = { ids: ['a'], anchor: 'a' };
    click(own);
    expect(menus.at(-1)).toMatchObject({ page: 'permission-answers', at: { trigger: { element: own } } });
  });

  describe('HS2-S6DZTY focus after a delete or merge removes the row', () => {
    // A refresh drops rows from the page's ids and the DOM together, as the controlled render does.
    const remove = (...ids: string[]) => {
      items = items.filter((id) => !ids.includes(id));
      for (const id of ids) row(id).remove();
    };
    const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
    const focused = () => (document.activeElement as HTMLElement | null)?.dataset.settingsItemId;

    it('moves focus to the next row, else the previous one, else leaves it on the document', async () => {
      row('b').focus();
      remove('b');
      await flush();
      expect(focused()).toBe('c');
      // The last row: the previous one.
      row('d').focus();
      remove('d');
      await flush();
      expect(focused()).toBe('c');
      // Several at once (a multi-select delete or merge): the next remaining after the tracked row.
      row('a').focus();
      remove('a');
      await flush();
      expect(focused()).toBe('c');
      // The only row: nothing is left, so focus stays on the document, not a container.
      remove('c');
      await flush();
      expect(document.activeElement).toBe(document.body);
    });

    it('follows a clicked row that never took focus (WebKit), and skips rows removed together', async () => {
      // WebKit leaves focus on the work area for a clicked button.
      const area = document.createElement('div');
      area.className = 'app-shell__work-area';
      area.tabIndex = 0;
      area.append(root);
      document.body.append(area);
      area.focus();
      click(row('b'));
      remove('b', 'c');
      await flush();
      expect(focused()).toBe('d');
      area.replaceWith(root);
    });

    it('leaves focus a person moved to another control, and an unchanged list, alone', async () => {
      const more = root.querySelector<HTMLElement>('#toolbar-more')!;
      row('b').focus();
      more.focus();
      remove('b');
      await flush();
      expect(document.activeElement).toBe(more);
      // A render that only adds a row moves nothing.
      row('c').focus();
      root.append(document.createElement('span'));
      await flush();
      expect(focused()).toBe('c');
    });

    it('treats the document, a disconnected node, and the work area as lost focus, and controls as held', () => {
      expect(settingsFocusLost(null)).toBe(true);
      expect(settingsFocusLost(document.body)).toBe(true);
      expect(settingsFocusLost(document.createElement('button'))).toBe(true);
      const owner = document.createElement('main');
      owner.setAttribute('data-work-area-focus-owner', '');
      document.body.append(owner);
      expect(settingsFocusLost(owner)).toBe(true);
      owner.remove();
      expect(settingsFocusLost(row('a'))).toBe(false);
    });
  });
});
