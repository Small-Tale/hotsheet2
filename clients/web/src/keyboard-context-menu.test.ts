import { beforeEach, describe, expect, it, type Mock, vi } from 'vitest';

import {
  isContextMenuKey,
  keyboardMenuFocus,
  keyboardMenuPoint,
  keyboardMenuTrigger,
  wireKeyboardContextMenu,
} from './keyboard-context-menu';

interface Registration {
  root: unknown;
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
  disposed: boolean;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    const registration = { root, event, selector, handle, disposed: false };
    registrations.push(registration);
    return () => {
      registration.disposed = true;
    };
  },
}));

const SELECTOR = '[data-surface]';
/** An element double: `inside` names the selectors its `closest` finds. */
const element = (inside: string[] = [], box = { left: 40, top: 100, right: 400, bottom: 132 }) =>
  ({
    closest: (selector: string) => (inside.includes(selector) ? {} : null),
    contains: () => true,
    getBoundingClientRect: () => box,
  }) as unknown as HTMLElement;
/** A keydown record whose `preventDefault` is a spy. */
type KeyRecord = Omit<KeyboardEvent, 'preventDefault'> & { readonly preventDefault: Mock };
const key = (init: Partial<KeyboardEvent> & { target?: unknown }) => {
  const record = {
    key: 'F10',
    shiftKey: true,
    defaultPrevented: false,
    target: element(),
    preventDefault: vi.fn(),
    ...init,
  };
  return record as unknown as KeyRecord;
};
const contextmenu = (owner: EventTarget) => {
  const event = new Event('contextmenu', { cancelable: true });
  owner.dispatchEvent(event);
  return event.defaultPrevented;
};

let owner: EventTarget, root: HTMLElement, later: Mock<(event: Event) => void>;
beforeEach(() => {
  registrations.length = 0;
  owner = new EventTarget();
  root = { ownerDocument: owner } as unknown as HTMLElement;
  // A surface's own `contextmenu` handling, which must not see the key's echo.
  later = vi.fn();
  vi.stubGlobal('window', { innerWidth: 1440, innerHeight: 900 });
  vi.stubGlobal('CSS', { escape: (value: string) => value });
});
const keydown = () => {
  const found = registrations.find((item) => item.event === 'keydown' && item.selector === SELECTOR);
  expect(found).toBeDefined();
  return (event: KeyRecord, target: Element) => found!.handle(event, target);
};

describe('isContextMenuKey (HS2-PR3HXJ)', () => {
  it('accepts the context-menu key and Shift+F10 only', () => {
    expect(isContextMenuKey({ key: 'ContextMenu', shiftKey: false })).toBe(true);
    expect(isContextMenuKey({ key: 'F10', shiftKey: true })).toBe(true);
    expect(isContextMenuKey({ key: 'F10', shiftKey: false })).toBe(false);
    expect(isContextMenuKey({ key: 'a', shiftKey: true })).toBe(false);
  });
});

describe('keyboardMenuTrigger (HS2-PR3HXJ)', () => {
  it('anchors below the focused control inside the target, or the target itself', () => {
    const target = element(),
      control = element([], { left: 300, top: 104, right: 324, bottom: 128 });
    expect(keyboardMenuFocus(target, { target: control })).toBe(control);
    expect(keyboardMenuTrigger(target, { target: control })).toEqual({
      x: 300,
      y: 128,
      trigger: { element: control, placement: 'bottom-start' },
    });
    // A target the press did not come from, or a non-element target, falls back to the matched element.
    const outside = Object.assign(element(), { contains: () => false });
    expect(keyboardMenuFocus(outside, { target: control })).toBe(outside);
    expect(keyboardMenuFocus(target, { target: null })).toBe(target);
    expect(keyboardMenuTrigger(target, { target: null })).toMatchObject({ x: 40, y: 132 });
  });
});

describe('keyboardMenuPoint (HS2-7JYX6T)', () => {
  it('is the focused control’s leading bottom corner as a point, with no box for Kerf to flip', () => {
    const target = element(),
      control = element([], { left: 8, top: 498, right: 219, bottom: 542 });
    expect(keyboardMenuPoint(target, { target: control })).toEqual({
      x: 8,
      y: 542,
      trigger: { element: control, placement: 'bottom-start', anchor: 'point' },
    });
    expect(keyboardMenuPoint(target, { target: null })).toMatchObject({ x: 40, y: 132, trigger: { element: target } });
  });
});

describe('wireKeyboardContextMenu (HS2-PR3HXJ)', () => {
  it('opens from Shift+F10 and the context-menu key and swallows exactly one browser echo', () => {
    const open = vi.fn(() => true);
    wireKeyboardContextMenu(root, SELECTOR, open);
    owner.addEventListener('contextmenu', later);
    const target = element(),
      first = key({});
    keydown()(first, target);
    expect(open).toHaveBeenCalledWith(target, first);
    expect(first.preventDefault).toHaveBeenCalledOnce();
    // Chromium's own keyboard contextmenu only suppresses the browser menu: no surface handler sees it.
    expect(contextmenu(owner)).toBe(true);
    expect(later).not.toHaveBeenCalled();
    // WebKit sends none; the next right-click (no key or press in between here) reaches the surface.
    expect(contextmenu(owner)).toBe(false);
    expect(later).toHaveBeenCalledOnce();
    const second = key({ key: 'ContextMenu', shiftKey: false });
    keydown()(second, target);
    expect(open).toHaveBeenCalledTimes(2);
    expect(contextmenu(owner)).toBe(true);
    expect(later).toHaveBeenCalledOnce();
  });

  it('re-arms pointer menus on the next key or pointer press after a key with no echo (WebKit)', () => {
    wireKeyboardContextMenu(
      root,
      SELECTOR,
      vi.fn(() => true),
    );
    owner.addEventListener('contextmenu', later);
    for (const press of ['pointerdown', 'mousedown', 'keydown']) {
      keydown()(key({}), element());
      owner.dispatchEvent(new Event(press));
      expect(contextmenu(owner), press).toBe(false);
    }
    expect(later).toHaveBeenCalledTimes(3);
  });

  it('leaves other keys, taken keys, text fields, open menus and declined targets alone', () => {
    const open = vi.fn(() => false);
    wireKeyboardContextMenu(root, SELECTOR, open);
    const cases = [
      [key({ shiftKey: false }), element()],
      [key({ key: 'a' }), element()],
      [key({ defaultPrevented: true }), element()],
      [
        key({ target: element(['input, textarea, select, [contenteditable=""], [contenteditable="true"]']) }),
        element(),
      ],
      [key({}), element(['[data-context-menu]'])],
    ] as const;
    for (const [event, target] of cases) {
      keydown()(event, target);
      expect(event.preventDefault).not.toHaveBeenCalled();
    }
    expect(open).not.toHaveBeenCalled();
    // A surface that declines keeps the key's default and arms no echo guard.
    const declined = key({});
    keydown()(declined, element());
    expect(open).toHaveBeenCalledOnce();
    expect(declined.preventDefault).not.toHaveBeenCalled();
    expect(contextmenu(owner)).toBe(false);
  });

  it('removes its delegate and document guard on disposal, and needs no document on a detached double', () => {
    const dispose = wireKeyboardContextMenu(
      root,
      SELECTOR,
      vi.fn(() => true),
    );
    keydown()(key({}), element());
    dispose();
    expect(registrations.every((item) => item.disposed)).toBe(true);
    expect(contextmenu(owner)).toBe(false);
    const detached = wireKeyboardContextMenu({} as HTMLElement, SELECTOR, () => true);
    detached();
  });
});
