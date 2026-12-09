import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  contextMenuAnchor,
  type ContextPopupMenuElement,
  maintainContextPopupMenuAnchor,
  menuTriggerAnchor,
  openContextPopupMenu,
  reanchorReplacedContextPopupMenus,
  viewportSafePointerPosition,
} from './context-menu-position';

afterEach(() => vi.unstubAllGlobals());

/**
 * A fake Kerf PopupMenu root (Kerf UI 5.0.0-beta.106): `openPopupMenu` dispatches an open request the
 * register answers by marking the opener `aria-expanded="true"`, which `isPopupMenuOpen` reads.
 */
function fakeMenuRoot() {
  const opener = {
    expanded: false,
    getAttribute: (name: string) => (name === 'aria-expanded' ? String(opener.expanded) : null),
  };
  return {
    opener,
    querySelector: () => opener,
    dispatchEvent: (event: Event) => {
      if (event.type === 'kui-popup-menu-open-request') opener.expanded = true;
      if (event.type === 'kui-popup-menu-close-request') opener.expanded = false;
      return true;
    },
  };
}

describe('maintainContextPopupMenuAnchor', () => {
  it('restores lost anchors and replacement hosts but never reopens a dismissed menu', () => {
    let changed = () => {};
    const disconnect = vi.fn();
    class FakeMutationObserver {
      constructor(callback: () => void) {
        changed = callback;
      }
      observe() {}
      disconnect() {
        disconnect();
      }
    }
    const listeners = new Map<string, (event: Event) => void>();
    vi.stubGlobal('MutationObserver', FakeMutationObserver);
    vi.stubGlobal('document', {
      body: {},
      addEventListener: (name: string, handler: (event: Event) => void) => listeners.set(name, handler),
      removeEventListener: (name: string) => listeners.delete(name),
    });
    const makeMenu = () => {
      const properties = new Map<string, string>(),
        root = fakeMenuRoot();
      return {
        ...root,
        get open() {
          return root.opener.expanded;
        },
        set open(value: boolean) {
          root.opener.expanded = value;
        },
        isConnected: true,
        style: {
          getPropertyValue: (name: string) => properties.get(name) ?? '',
          setProperty: (name: string, value: string) => properties.set(name, value),
        },
        getAttribute: () => [...properties].map(([name, value]) => `${name}:${value}`).join(';') || null,
        properties,
      };
    };
    const first = makeMenu(),
      second = makeMenu();
    let current = first;
    const root = { querySelector: () => current } as unknown as ParentNode;
    const stop = maintainContextPopupMenuAnchor('[data-inspector-status-menu]', { x: 418, y: 267 }, () => true, root);
    expect(first.open).toBe(true);
    expect(first.getAttribute()).toContain('418px');
    first.properties.clear();
    changed();
    expect(first.getAttribute()).toContain('267px');
    current = second;
    changed();
    expect(second.open).toBe(true);
    second.open = false;
    changed();
    expect(second.open).toBe(false);
    expect(disconnect).toHaveBeenCalledOnce();
    expect(listeners.has('toggle')).toBe(false);
    stop();
  });
  it('stops observing once the observed menu panel closes itself (its popover toggle)', () => {
    const disconnect = vi.fn();
    vi.stubGlobal(
      'MutationObserver',
      class {
        observe() {}
        disconnect() {
          disconnect();
        }
      },
    );
    const listeners = new Map<string, (event: Event) => void>();
    vi.stubGlobal('document', {
      body: {},
      addEventListener: (name: string, handler: (event: Event) => void) => listeners.set(name, handler),
      removeEventListener: (name: string) => listeners.delete(name),
    });
    class FakeElement {
      readonly fake = true;
    }
    vi.stubGlobal('HTMLElement', FakeElement);
    // Kerf's public `closedPopupMenuRoot` checks `instanceof Element` (HS2-HJNN9T).
    vi.stubGlobal('Element', FakeElement);
    const fake = fakeMenuRoot();
    const panel: FakeElement & { parentElement?: object; matches: (selector: string) => boolean } = Object.assign(
      new FakeElement(),
      {
        matches: (selector: string) => selector === '.kui-popup-menu__menu',
      },
    );
    const menu = Object.assign(new FakeElement(), fake, {
      isConnected: true,
      style: { setProperty: () => undefined },
      getAttribute: () => null,
      matches: (selector: string) => selector === '.kui-popup-menu',
      // The root's own panel for Kerf's top-level check; its opener for every other query.
      querySelector: (selector: string) => (selector.includes('__menu') ? panel : fake.opener),
    });
    panel.parentElement = menu;
    const root = { querySelector: () => menu } as unknown as ParentNode;
    maintainContextPopupMenuAnchor('[data-inspector-status-menu]', { x: 1, y: 2 }, () => true, root);
    expect(menu.opener.expanded).toBe(true);
    // An opening toggle is not a dismissal.
    listeners.get('toggle')!({ type: 'toggle', newState: 'open', target: panel } as unknown as Event);
    expect(disconnect).not.toHaveBeenCalled();
    listeners.get('toggle')!({ type: 'toggle', newState: 'closed', target: panel } as unknown as Event);
    expect(disconnect).toHaveBeenCalledOnce();
    expect(listeners.has('toggle')).toBe(false);
  });
});

describe('reanchorReplacedContextPopupMenus', () => {
  it('opens each new or re-rendered host once and resets after dismissal (HS2-H4JZDQ)', () => {
    // Kerf renders the context anchor into the menu's inline style (KF-FXGW0C), so a changed style
    // or a replacement host reopens; an unchanged one is left alone.
    const makeMenu = (style: string) => {
      const state = { style, opens: 0 };
      const menu = {
        querySelector: () => null,
        dispatchEvent: (event: Event) => {
          if (event.type === 'kui-popup-menu-open-request') state.opens += 1;
          return true;
        },
        getAttribute: (name: string) => (name === 'style' ? state.style : null),
      } as unknown as ContextPopupMenuElement;
      return { menu, state };
    };
    const first = makeMenu('anchor-a'),
      second = makeMenu('anchor-a'),
      opened = new Map<string, ContextPopupMenuElement>();
    let current = first.menu;
    const root = { querySelector: () => current } as unknown as ParentNode;

    reanchorReplacedContextPopupMenus(['ticket'], opened, root);
    expect(first.state.opens).toBe(1);
    reanchorReplacedContextPopupMenus(['ticket'], opened, root);
    expect(first.state.opens).toBe(1);
    first.state.style = 'anchor-b';
    reanchorReplacedContextPopupMenus(['ticket'], opened, root);
    expect(first.state.opens).toBe(2);

    current = second.menu;
    reanchorReplacedContextPopupMenus(['ticket'], opened, root);
    expect(second.state.opens).toBe(1);
    reanchorReplacedContextPopupMenus(['ticket'], opened, root);
    expect(second.state.opens).toBe(1);

    reanchorReplacedContextPopupMenus([], opened, root);
    expect(opened.size).toBe(0);
    reanchorReplacedContextPopupMenus(['ticket'], opened, root);
    expect(second.state.opens).toBe(2);
  });

  it('skips a surface whose menu is not rendered', () => {
    const opened = new Map<string, ContextPopupMenuElement>();
    reanchorReplacedContextPopupMenus(['ticket'], opened, { querySelector: () => null } as unknown as ParentNode);
    expect(opened.size).toBe(0);
  });
});

describe('menuTriggerAnchor (HS2-52JZA3)', () => {
  const button = (rect: { left: number; right: number; bottom: number }) =>
    ({ getBoundingClientRect: () => rect }) as unknown as HTMLElement;

  it('anchors to the button box with its trailing or leading bottom corner as the fallback point', () => {
    const trailing = button({ left: 868, right: 900, bottom: 120 });
    expect(menuTriggerAnchor(trailing)).toEqual({
      x: 900,
      y: 120,
      trigger: { element: trailing, placement: 'bottom-end' },
    });
    const leading = button({ left: 40, right: 72, bottom: 800 });
    expect(menuTriggerAnchor(leading, 'start')).toEqual({
      x: 40,
      y: 800,
      trigger: { element: leading, placement: 'bottom-start' },
    });
  });

  it('keeps the fallback point finite for a detached button', () => {
    const detached = button({ left: Number.NaN, right: Number.NaN, bottom: Number.POSITIVE_INFINITY });
    expect(menuTriggerAnchor(detached)).toMatchObject({ x: 0, y: 0 });
  });
});

describe('openContextPopupMenu (HS2-52JZA3)', () => {
  const recordingMenu = () => {
    const requests: { type: string; detail: unknown }[] = [];
    const menu = {
      style: { setProperty: () => undefined },
      dispatchEvent: (event: Event) => {
        requests.push({ type: event.type, detail: (event as CustomEvent).detail });
        return true;
      },
    } as unknown as ContextPopupMenuElement;
    return { menu, requests };
  };

  it('anchors a button-opened menu to its trigger box, below it when it fits', () => {
    const { menu, requests } = recordingMenu(),
      element = { isConnected: true } as unknown as HTMLElement;
    openContextPopupMenu(menu, { x: 900, y: 120, trigger: { element, placement: 'bottom-end' } });
    expect(requests).toEqual([
      {
        type: 'kui-popup-menu-open-request',
        detail: { point: { x: 900, y: 120 }, placement: 'bottom-end', opener: element, anchorElement: element },
      },
    ]);
  });

  it('opens a point-anchored trigger at its point, still returning focus to the trigger (HS2-7JYX6T)', () => {
    const { menu, requests } = recordingMenu(),
      element = { isConnected: true } as unknown as HTMLElement;
    openContextPopupMenu(menu, { x: 8, y: 542, trigger: { element, placement: 'bottom-start', anchor: 'point' } });
    expect(requests).toEqual([
      {
        type: 'kui-popup-menu-open-request',
        detail: { point: { x: 8, y: 542 }, placement: 'bottom-start', opener: element, anchorElement: undefined },
      },
    ]);
  });

  it('opens a pointer menu, or a menu without state, at its rendered anchor point', () => {
    for (const state of [undefined, { x: 10, y: 20 }, { x: 10, y: 20, trigger: undefined }, 'open', null]) {
      const { menu, requests } = recordingMenu();
      openContextPopupMenu(menu, state);
      expect(requests).toEqual([{ type: 'kui-popup-menu-open-request', detail: {} }]);
    }
  });
});

describe('viewportSafePointerPosition', () => {
  it('preserves a pointer at the viewport edge for measured popup collision handling', () => {
    expect(viewportSafePointerPosition(998, 698, 1000, 700)).toEqual({ x: 998, y: 698 });
    expect(viewportSafePointerPosition(Number.NaN, Number.POSITIVE_INFINITY, 1000, 700)).toEqual({ x: 0, y: 0 });
  });
  it('only clamps coordinates which are actually outside the viewport', () => {
    expect(viewportSafePointerPosition(-20, 730, 1000, 700)).toEqual({ x: 0, y: 700 });
  });
  it('accepts an edge inset while preserving interior points and extremely small viewports', () => {
    expect(viewportSafePointerPosition(998, 698, 1000, 700, 8)).toEqual({ x: 992, y: 692 });
    expect(viewportSafePointerPosition(2, 2, 1000, 700, 8)).toEqual({ x: 8, y: 8 });
    expect(viewportSafePointerPosition(123, 456, 1000, 700, 8)).toEqual({ x: 123, y: 456 });
    expect(viewportSafePointerPosition(2, 12, 10, 14, 8)).toEqual({ x: 5, y: 7 });
  });
});

describe('contextMenuAnchor', () => {
  it('passes finite points through and replaces missing coordinates with 0', () => {
    expect(contextMenuAnchor(12.5, 40)).toEqual({ x: 12.5, y: 40 });
    expect(contextMenuAnchor(Number.NaN, Number.NEGATIVE_INFINITY)).toEqual({ x: 0, y: 0 });
  });
});
