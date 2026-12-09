import { afterEach, describe, expect, it } from 'vitest';

import { demoModule, terminalVisibilityDemoContextMenu } from './terminal-visibility-demo';

/** A demo group tab strip: the Default tab and one named group, as the demo renders their identities. */
function mount() {
  const root = document.createElement('div');
  root.innerHTML =
    '<button type="button" role="tab" data-visibility-group-id="default">Default</button>' +
    '<button type="button" role="tab" data-visibility-group-id="focus">Focus</button>';
  document.body.replaceChildren(root);
  const dispose = demoModule.wire!(root);
  const tab = (id: string) => root.querySelector<HTMLElement>(`[data-visibility-group-id="${id}"]`)!;
  const press = (id: string, init: KeyboardEventInit) => {
    const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
    tab(id).focus();
    tab(id).dispatchEvent(event);
    return event.defaultPrevented;
  };
  return { dispose, tab, press };
}

afterEach(() => {
  terminalVisibilityDemoContextMenu.value = undefined;
});

describe('Terminal visibility demo group tab keyboard menu (HS2-XT3BA1)', () => {
  it('opens a named group menu from Shift+F10 or the context-menu key, never the Default tab', () => {
    const { dispose, tab, press } = mount();
    expect(press('default', { key: 'F10', shiftKey: true })).toBe(false);
    expect(terminalVisibilityDemoContextMenu.value).toBeUndefined();
    expect(press('focus', { key: 'F10' })).toBe(false);
    expect(terminalVisibilityDemoContextMenu.value).toBeUndefined();
    expect(press('focus', { key: 'F10', shiftKey: true })).toBe(true);
    expect(terminalVisibilityDemoContextMenu.value).toMatchObject({ id: 'focus' });
    // Chromium's echo of the key only blocks the browser menu; it does not reopen at the pointer.
    terminalVisibilityDemoContextMenu.value = undefined;
    const echo = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 40 });
    tab('focus').dispatchEvent(echo);
    expect(echo.defaultPrevented).toBe(true);
    expect(terminalVisibilityDemoContextMenu.value).toBeUndefined();
    // The context-menu key behaves the same after another key.
    expect(press('focus', { key: 'ContextMenu' })).toBe(true);
    expect(terminalVisibilityDemoContextMenu.value).toMatchObject({ id: 'focus' });
    dispose();
    terminalVisibilityDemoContextMenu.value = undefined;
    expect(press('focus', { key: 'ContextMenu' })).toBe(false);
    expect(terminalVisibilityDemoContextMenu.value).toBeUndefined();
  });
});
