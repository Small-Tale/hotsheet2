import { signal } from 'kerfjs';
import { afterEach, describe, expect, it } from 'vitest';

import type { SavedViewContextMenuState } from '../components/saved-view-context-menu';
import type { TerminalVisibilityMenuState } from '../components/terminal-visibility-dialog';
import { type TerminalInteractionsDependencies, wireTerminalInteractions } from './terminals';
import {
  type ViewAndSavedViewInteractionsDependencies,
  wireViewAndSavedViewInteractions,
} from './views-and-saved-views';

/**
 * HS2-PR3HXJ: saved views and terminal visibility groups open their menus from Shift+F10 and the
 * context-menu key, below the focused control, once per key even when Chromium also sends its own
 * keyboard `contextmenu`. These groups wire `document.body`, so the cases run in a real DOM.
 */
const press = (target: HTMLElement, init: KeyboardEventInit) => {
  const event = new KeyboardEvent('keydown', { ...init, bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
};
const echo = (target: HTMLElement) => {
  const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
};
const boxed = (element: HTMLElement, left: number, bottom: number) => {
  element.getBoundingClientRect = () => ({ left, right: left + 120, top: bottom - 28, bottom }) as DOMRect;
  return element;
};

afterEach(() => {
  document.body.replaceChildren();
});

describe('saved view keyboard menu (HS2-PR3HXJ)', () => {
  it('opens the saved view’s menu below its focused row, once, and not from inside the open menu', () => {
    const savedViewMenu = signal<SavedViewContextMenuState | undefined>(undefined);
    const dispose = wireViewAndSavedViewInteractions({
      savedViewMenu,
    } as unknown as ViewAndSavedViewInteractionsDependencies);
    document.body.innerHTML = `
      <div class="view-navigation__item" data-saved-view-id="v1" data-saved-view-label="Mine">
        <button type="button" data-action="select-view" data-item-id="v1">Mine</button>
      </div>
      <div class="view-navigation__item"><button type="button" data-action="select-view">All</button></div>
      <div data-context-menu="saved-view" data-saved-view-id="v1"><button type="button">Rename</button></div>`;
    const row = boxed(document.querySelector<HTMLElement>('[data-item-id="v1"]')!, 16, 220);
    const key = press(row, { key: 'F10', shiftKey: true });
    expect(key.defaultPrevented).toBe(true);
    // HS2-7JYX6T: at the row's leading bottom corner as a point Kerf shifts, not a box it flips; the row
    // stays the opener focus returns to.
    expect(savedViewMenu.value).toEqual({
      id: 'v1',
      label: 'Mine',
      x: 16,
      y: 220,
      trigger: { element: row, placement: 'bottom-start', anchor: 'point' },
    });
    // Chromium's own keyboard contextmenu opens nothing else (its point would be the viewport origin).
    expect(echo(row).defaultPrevented).toBe(true);
    expect(savedViewMenu.value?.x).toBe(16);
    // A built-in view has no saved-view menu, and the open menu's own keys stay its own.
    savedViewMenu.value = undefined;
    const builtIn = press(document.querySelector<HTMLElement>('[data-action="select-view"]:not([data-item-id])')!, {
      key: 'ContextMenu',
    });
    const inMenu = press(document.querySelector<HTMLElement>('[data-context-menu] button')!, {
      key: 'F10',
      shiftKey: true,
    });
    expect([builtIn.defaultPrevented, inMenu.defaultPrevented, savedViewMenu.value]).toEqual([false, false, undefined]);
    dispose();
    expect(press(row, { key: 'ContextMenu' }).defaultPrevented).toBe(false);
  });
});

describe('terminal visibility group keyboard menu (HS2-PR3HXJ)', () => {
  it('opens a custom group’s menu below its focused tab, and never the default group’s', () => {
    const terminalVisibilityContextMenu = signal<TerminalVisibilityMenuState | undefined>(undefined);
    // Only what wiring and teardown touch: the drawer search and bulk-input signals, and the menu signal.
    const dispose = wireTerminalInteractions({
      terminalVisibilityContextMenu,
      terminalSearchModel: { state: signal({ query: '' }) },
      terminalSearchOpen: signal(false),
      terminalDrawerSelected: signal(undefined),
      terminalSearchResults: signal(undefined),
      terminalBulkInput: signal(undefined),
    } as unknown as TerminalInteractionsDependencies);
    document.body.innerHTML = `
      <div data-visibility-group-id="default"><button type="button" role="tab">All</button></div>
      <div data-visibility-group-id="g1"><button type="button" role="tab">Build</button></div>`;
    const tab = boxed(document.querySelector<HTMLElement>('[data-visibility-group-id="g1"] button')!, 300, 80);
    expect(press(tab, { key: 'ContextMenu' }).defaultPrevented).toBe(true);
    expect(terminalVisibilityContextMenu.value).toEqual({
      id: 'g1',
      x: 300,
      y: 80,
      trigger: { element: tab, placement: 'bottom-start' },
    });
    expect(echo(tab).defaultPrevented).toBe(true);
    expect(terminalVisibilityContextMenu.value?.x).toBe(300);
    terminalVisibilityContextMenu.value = undefined;
    const fixed = press(document.querySelector<HTMLElement>('[data-visibility-group-id="default"] button')!, {
      key: 'F10',
      shiftKey: true,
    });
    expect(fixed.defaultPrevented).toBe(false);
    expect(terminalVisibilityContextMenu.value).toBeUndefined();
    dispose();
  });
});
