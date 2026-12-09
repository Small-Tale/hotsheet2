import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { RegisteredProjects } from '../features/registered-projects';
import type { RemoteDevices } from '../features/remote-devices';
import { type CommandSettingsEditorBindings, wireCommandSettingsEditor } from './command-settings-editor-interactions';
import { wireRegisteredProjectsSettings } from './registered-projects-settings-interactions';
import { wireRemoteDevicesSettings } from './remote-devices-settings-interactions';

/**
 * HS2-JJQNTW: command settings rows, App Settings → Projects and App Settings → Devices open their
 * trailing "…" PopupMenu from Shift+F10 and the context-menu key, as WebKit sends no keyboard
 * `contextmenu`. The menu anchors to the focused row control, which Kerf returns focus to on Escape,
 * and Chromium's own keyboard `contextmenu` echo opens nothing more.
 */
const popup = vi.hoisted(() => ({
  open: new Set<Element>(),
  at: [] as { menu: Element; x: number; y: number; options: Record<string, unknown> }[],
  plain: [] as Element[],
}));
vi.mock('@kerfjs/ui/popup-menu', () => ({
  isPopupMenuOpen: (menu: Element) => popup.open.has(menu),
  openPopupMenu: (menu: Element) => {
    popup.plain.push(menu);
    popup.open.add(menu);
  },
  openPopupMenuAt: (menu: Element, x: number, y: number, options: Record<string, unknown> = {}) => {
    popup.at.push({ menu, x, y, options });
    popup.open.add(menu);
  },
  closePopupMenu: (menu: Element) => popup.open.delete(menu),
  closedPopupMenuRoot: () => undefined,
}));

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
  element.getBoundingClientRect = () => ({ left, right: left + 200, top: bottom - 28, bottom }) as DOMRect;
  return element;
};

let root: HTMLElement;
beforeEach(() => {
  popup.open.clear();
  popup.at.length = 0;
  popup.plain.length = 0;
  root = document.createElement('div');
  document.body.append(root);
});
afterEach(() => {
  document.body.replaceChildren();
});

/**
 * The shared contract: each key opens the row's own menu once, below the focused control that becomes
 * Kerf's opener, the browser echo opens nothing more, and a key inside the open menu stays the menu's.
 */
function expectKeyboardMenu(primary: HTMLElement, menu: HTMLElement, trigger: HTMLElement) {
  boxed(primary, 24, 140);
  for (const init of [{ key: 'F10', shiftKey: true }, { key: 'ContextMenu' }]) {
    popup.open.clear();
    popup.at.length = 0;
    const key = press(primary, init);
    expect(key.defaultPrevented, init.key).toBe(true);
    expect(popup.at).toEqual([
      {
        menu,
        x: 24,
        y: 140,
        options: { placement: 'bottom-start', opener: primary, anchorTo: 'opener' },
      },
    ]);
    // Chromium's own keyboard contextmenu is suppressed before the row's pointer path opens it again.
    const browser = echo(primary);
    expect(browser.defaultPrevented).toBe(true);
    expect(popup.plain).toEqual([]);
    expect(popup.at).toHaveLength(1);
    // A second key while the menu is open is left to the menu.
    const again = press(primary, init);
    expect(again.defaultPrevented).toBe(false);
    expect(popup.at).toHaveLength(1);
  }
  // The "…" button is a row control too: it becomes the opener for its own key.
  popup.open.clear();
  popup.at.length = 0;
  press(boxed(trigger, 300, 140), { key: 'F10', shiftKey: true });
  expect(popup.at.map((item) => item.options.opener)).toEqual([trigger]);
  // A plain F10 or another key opens nothing.
  popup.open.clear();
  popup.at.length = 0;
  for (const init of [{ key: 'F10' }, { key: 'Enter', shiftKey: true }]) {
    expect(press(primary, init).defaultPrevented).toBe(false);
  }
  expect(popup.at).toEqual([]);
}

describe('settings row keyboard menus (HS2-JJQNTW)', () => {
  it('opens a command row’s menu from Shift+F10 and the context-menu key', () => {
    const dispose = wireCommandSettingsEditor(root, {
      ownsCommand: () => true,
      selection: () => [],
      orderedIds: () => ['lint'],
    } as unknown as CommandSettingsEditorBindings);
    root.innerHTML = `
      <div class="command-settings-editor__row" data-command-id="lint">
        <button type="button" data-action="select-command">Lint project</button>
        <div data-component="popup-menu"><button type="button" aria-haspopup="menu">Actions for Lint project</button></div>
      </div>`;
    const row = root.querySelector<HTMLElement>('.command-settings-editor__row')!;
    expectKeyboardMenu(
      row.querySelector<HTMLElement>('[data-action="select-command"]')!,
      row.querySelector<HTMLElement>('[data-component="popup-menu"]')!,
      row.querySelector<HTMLElement>('[aria-haspopup="menu"]')!,
    );
    dispose();
  });

  it('opens an App Settings → Projects row’s menu from Shift+F10 and the context-menu key', () => {
    const remove = vi.fn();
    const dispose = wireRegisteredProjectsSettings(root, { remove } as unknown as RegisteredProjects);
    root.innerHTML = `
      <div data-registered-project="api-1a2b3c4d5e6f">
        <button type="button" data-action="open-registered-project-actions">api</button>
        <div data-component="popup-menu"><button type="button" aria-haspopup="menu">Actions for api</button></div>
      </div>`;
    const row = root.querySelector<HTMLElement>('[data-registered-project]')!;
    expectKeyboardMenu(
      row.querySelector<HTMLElement>('button')!,
      row.querySelector<HTMLElement>('[data-component="popup-menu"]')!,
      row.querySelector<HTMLElement>('[aria-haspopup="menu"]')!,
    );
    expect(remove).not.toHaveBeenCalled();
    dispose();
  });

  it('opens an App Settings → Devices row’s menu from Shift+F10 and the context-menu key', () => {
    const dispose = wireRemoteDevicesSettings(root, { list: { value: undefined } } as unknown as RemoteDevices);
    root.innerHTML = `
      <div data-remote-device="01SYNTHETICLAPTOP">
        <button type="button" data-action="open-remote-device-actions">Synthetic laptop</button>
        <div data-component="popup-menu"><button type="button" aria-haspopup="menu">Actions for Synthetic laptop</button></div>
      </div>`;
    const row = root.querySelector<HTMLElement>('[data-remote-device]')!;
    expectKeyboardMenu(
      row.querySelector<HTMLElement>('button')!,
      row.querySelector<HTMLElement>('[data-component="popup-menu"]')!,
      row.querySelector<HTMLElement>('[aria-haspopup="menu"]')!,
    );
    dispose();
  });

  it('leaves a row without a menu, and a text field in a row, to the browser', () => {
    const dispose = wireRegisteredProjectsSettings(root, {} as RegisteredProjects);
    root.innerHTML = `
      <div data-registered-project="bare"><button type="button">bare</button></div>
      <div data-registered-project="field"><input aria-label="Alias" />
        <div data-component="popup-menu"><button type="button">Actions</button></div></div>`;
    expect(
      press(root.querySelector<HTMLElement>('[data-registered-project="bare"] button')!, {
        key: 'F10',
        shiftKey: true,
      }).defaultPrevented,
    ).toBe(false);
    expect(press(root.querySelector<HTMLElement>('input')!, { key: 'F10', shiftKey: true }).defaultPrevented).toBe(
      false,
    );
    expect(popup.at).toEqual([]);
    dispose();
    // Disposed: the key is left alone.
    root.innerHTML = `<div data-registered-project="x"><button type="button">x</button>
      <div data-component="popup-menu"></div></div>`;
    expect(press(root.querySelector<HTMLElement>('button')!, { key: 'F10', shiftKey: true }).defaultPrevented).toBe(
      false,
    );
  });
});
