import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { type DismissibleContextMenu, wireContextMenuDismissal } from './context-menu-dismissal';

interface Registration {
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => {
  const register = (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    const registration = { event, selector, handle };
    registrations.push(registration);
    return () => {
      registrations.splice(registrations.indexOf(registration), 1);
    };
  };
  return { ...(await original<typeof import('kerfjs')>()), delegate: register, delegateCapture: register };
});

type Listener = (event: Event) => void;
function fakeRoot() {
  const listeners = new Map<string, Set<Listener>>();
  return {
    listeners,
    addEventListener: (type: string, listener: Listener) => {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type)!.add(listener);
    },
    removeEventListener: (type: string, listener: Listener) => {
      listeners.get(type)?.delete(listener);
    },
    dispatch(type: string, event: object) {
      for (const listener of listeners.get(type) ?? []) listener(event as Event);
    },
  };
}
/** A press whose composed path holds an element matching only `matching`. */
const press = (...matching: string[]) => ({
  composedPath: () => [{ matches: (selector: string) => selector.split(', ').some((part) => matching.includes(part)) }],
});

function menu(surface: string, options: Partial<DismissibleContextMenu> = {}) {
  const state = { open: true };
  return {
    state,
    menu: {
      surface,
      isOpen: () => state.open,
      close: vi.fn(() => {
        state.open = false;
      }),
      ...options,
    } satisfies DismissibleContextMenu,
  };
}

describe('wireContextMenuDismissal (HS2-AFCWNG)', () => {
  beforeEach(() => {
    registrations.length = 0;
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('closes only menus the press lands outside of, honoring ignored triggers', () => {
    const root = fakeRoot(),
      ticket = menu('ticket'),
      attachment = menu('attachment', { ignore: '[data-action="open-attachment-menu"]' });
    wireContextMenuDismissal(root as unknown as HTMLElement, [ticket.menu, attachment.menu]);
    root.dispatch('pointerdown', press('[data-context-menu="ticket"]'));
    expect(ticket.menu.close).not.toHaveBeenCalled();
    expect(attachment.menu.close).toHaveBeenCalledTimes(1);
    attachment.state.open = true;
    root.dispatch('pointerdown', press('[data-action="open-attachment-menu"]'));
    expect(attachment.menu.close).toHaveBeenCalledTimes(1);
    expect(ticket.menu.close).toHaveBeenCalledTimes(1);
    // A closed menu is not closed again by a later press.
    root.dispatch('pointerdown', press());
    expect(ticket.menu.close).toHaveBeenCalledTimes(1);
  });

  it('closes open menus on Escape unless a menu opts out, and ignores other keys', () => {
    const root = fakeRoot(),
      terminal = menu('terminal'),
      visibility = menu('terminal-visibility-group', { escape: false });
    wireContextMenuDismissal(root as unknown as HTMLElement, [terminal.menu, visibility.menu]);
    root.dispatch('keydown', { key: 'Enter' });
    expect(terminal.menu.close).not.toHaveBeenCalled();
    root.dispatch('keydown', { key: 'Escape' });
    expect(terminal.menu.close).toHaveBeenCalledTimes(1);
    expect(visibility.menu.close).not.toHaveBeenCalled();
  });

  it('defers a Kerf menu close dismissal for opted-in menus only, and skips submenus and openings', () => {
    // A Kerf PopupMenu closes its top-level `.kui-popup-menu__menu` popover, whose `toggle` reports
    // `newState: "closed"` (Kerf UI beta.106); nested submenus are menus too, inside an item.
    class FakeElement {
      panel: FakeElement | null = null;
      constructor(
        readonly classes: string[],
        readonly parentElement: FakeElement | null = null,
        readonly dataset: Record<string, string> = {},
      ) {
        // Kerf's public `closedPopupMenuRoot` asks the root for its own top-level panel (HS2-HJNN9T).
        if (parentElement && classes.includes('kui-popup-menu__menu')) parentElement.panel = this;
      }
      matches(selector: string) {
        return selector.split(', ').some((part) => this.classes.includes(part.replace(/^\./, '')));
      }
      querySelector() {
        return this.panel;
      }
    }
    vi.stubGlobal('HTMLElement', FakeElement);
    vi.stubGlobal('Element', FakeElement);
    try {
      const root = fakeRoot(),
        hiding = menu('attachment', { hide: true }),
        plain = menu('ticket');
      wireContextMenuDismissal(root as unknown as HTMLElement, [hiding.menu, plain.menu]);
      const menuRoot = (surface: string) => new FakeElement(['kui-popup-menu'], null, { contextMenu: surface }),
        panelOf = (host: FakeElement) => new FakeElement(['kui-popup-menu__menu'], host),
        toggle = (target: FakeElement, newState: 'open' | 'closed') => {
          root.dispatch('toggle', { type: 'toggle', newState, target });
        },
        attachmentPanel = panelOf(menuRoot('attachment'));
      // An opening, a submenu closing inside an item, and another surface's menu do not dismiss it.
      toggle(attachmentPanel, 'open');
      toggle(panelOf(new FakeElement(['kui-popup-menu__item'], menuRoot('attachment'))), 'closed');
      toggle(panelOf(menuRoot('ticket')), 'closed');
      vi.runAllTimers();
      expect(hiding.menu.close).not.toHaveBeenCalled();
      expect(plain.menu.close).not.toHaveBeenCalled();
      toggle(attachmentPanel, 'closed');
      // An item's click handler still reads the open state before the deferred close.
      expect(hiding.menu.close).not.toHaveBeenCalled();
      vi.runAllTimers();
      expect(hiding.menu.close).toHaveBeenCalledTimes(1);
      // A close after something else already closed it is a no-op.
      toggle(attachmentPanel, 'closed');
      vi.runAllTimers();
      expect(hiding.menu.close).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('keeps a newly opened context menu when an older close timer runs', () => {
    class FakeElement {
      panel: FakeElement | null = null;
      constructor(
        readonly className: string,
        readonly parentElement: FakeElement | null = null,
        readonly dataset: Record<string, string> = {},
      ) {
        if (parentElement && className === 'kui-popup-menu__menu') parentElement.panel = this;
      }
      matches(selector: string) {
        return selector === `.${this.className}`;
      }
      querySelector() {
        return this.panel;
      }
    }
    // Kerf's public `closedPopupMenuRoot` checks `instanceof Element` (HS2-HJNN9T).
    vi.stubGlobal('Element', FakeElement);
    const root = fakeRoot(),
      oldState = { ticketKey: 'OLD' },
      newState = { ticketKey: 'NEW' };
    let current: typeof oldState | undefined = oldState;
    const close = vi.fn(() => {
      current = undefined;
    });
    wireContextMenuDismissal(root as unknown as HTMLElement, [
      {
        surface: 'ticket',
        isOpen: () => Boolean(current),
        close,
        hide: true,
        stateToken: () => current,
      },
    ]);
    const host = new FakeElement('kui-popup-menu', null, { contextMenu: 'ticket' });
    root.dispatch('toggle', {
      type: 'toggle',
      newState: 'closed',
      target: new FakeElement('kui-popup-menu__menu', host),
    });
    current = newState;
    vi.runAllTimers();
    expect(close).not.toHaveBeenCalled();
    expect(current).toBe(newState);
  });

  it('registers no close listener without opted-in menus and removes every listener on dispose', () => {
    const root = fakeRoot(),
      ticket = menu('ticket');
    const dispose = wireContextMenuDismissal(root as unknown as HTMLElement, [ticket.menu]);
    expect(root.listeners.get('toggle')?.size ?? 0).toBe(0);
    dispose();
    root.dispatch('pointerdown', press());
    root.dispatch('keydown', { key: 'Escape' });
    expect(ticket.menu.close).not.toHaveBeenCalled();
    expect([...root.listeners.values()].every((set) => set.size === 0)).toBe(true);
  });
});
