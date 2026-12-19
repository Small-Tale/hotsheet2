import { afterEach, describe, expect, it, vi } from 'vitest';

import { defined } from './test-defined';
import {
  dismissLiftedOverlay,
  openModalDialogs,
  openTopLayerOverlays,
  overlayScrollAtPress,
  restorePressedOverlayScroll,
  TOP_LAYER_DISMISS_ATTRIBUTE,
  TOP_LAYER_OVERLAY_ATTRIBUTE,
  TOP_LAYER_PRESENTATION_KEY_ATTRIBUTE,
  TOP_LAYER_PRESENTED_EVENT,
  wireTopLayerOverlays,
} from './top-layer-overlay';

type Layer = 'closed' | 'popover' | 'modal';

/**
 * A marked overlay stand-in whose top-layer state the test controls (no DOM in unit tests). `dialog`
 * gives it the `showModal()`/`close()` of a `<dialog>`; a plain element only has the popover API.
 */
function overlay({
  layer = 'closed',
  connected = true,
  dialog = false,
}: { layer?: Layer; connected?: boolean; dialog?: boolean } = {}) {
  const element = {
    layer,
    inert: false,
    /** Whether the overlay was `inert` at each `showPopover()`, when a `<dialog>` would focus a child. */
    inertAtShow: [] as boolean[],
    calls: [] as string[],
    dispatchEvent: vi.fn((event: Event) => Boolean(event)),
    presentationKey: '',
    getAttribute: () => element.presentationKey,
    isConnected: connected,
    localName: dialog ? 'dialog' : 'div',
    hasAttribute: (name: string) => name === TOP_LAYER_OVERLAY_ATTRIBUTE,
    focus: vi.fn(() => {
      element.calls.push('focus');
    }),
    matches: (selector: string) =>
      (selector === ':popover-open' && element.layer === 'popover') ||
      (selector === ':modal' && element.layer === 'modal'),
    showPopover: vi.fn(() => {
      element.inertAtShow.push(element.inert);
      element.calls.push('showPopover');
      element.layer = 'popover';
    }),
    hidePopover: vi.fn(() => {
      element.calls.push('hidePopover');
      element.layer = 'closed';
    }),
    ...(dialog
      ? {
          showModal: vi.fn(() => {
            element.calls.push('showModal');
            element.layer = 'modal';
          }),
          close: vi.fn(() => {
            element.calls.push('close');
            element.layer = 'closed';
          }),
        }
      : {}),
  };
  return element;
}

/** A foreign modal: a native `<dialog>` or a Web Awesome host whose dialog is in its shadow root. */
function modalHost({ kind = 'wa-dialog', modal = true } = {}) {
  const dialog = { matches: (selector: string) => selector === ':modal' && host.modal };
  const host = {
    modal,
    localName: kind,
    hasAttribute: () => false,
    matches: (selector: string) => selector === ':modal' && host.modal,
    shadowRoot: kind === 'dialog' ? null : { querySelector: () => dialog },
  };
  return host;
}

type FakeOverlay = ReturnType<typeof overlay>;
type FakeModal = ReturnType<typeof modalHost>;

function root(overlays: FakeOverlay[], modals: FakeModal[] = []) {
  const selectors: string[] = [],
    listeners = new Map<string, ((event: unknown) => void)[]>();
  return {
    selectors,
    overlays,
    modals,
    listeners,
    ownerDocument: { activeElement: null as Element | null },
    querySelectorAll(selector: string) {
      selectors.push(selector);
      return selector.includes(TOP_LAYER_OVERLAY_ATTRIBUTE) ? this.overlays : [...this.overlays, ...this.modals];
    },
    addEventListener: vi.fn((type: string, listener: (event: unknown) => void) => {
      listeners.set(type, [...(listeners.get(type) ?? []), listener]);
    }),
    removeEventListener: vi.fn((type: string, listener: (event: unknown) => void) => {
      listeners.set(
        type,
        (listeners.get(type) ?? []).filter((candidate) => candidate !== listener),
      );
    }),
    dispatch(type: string, event: unknown = {}) {
      for (const listener of listeners.get(type) ?? []) listener(event);
    },
  };
}

function open(container: ReturnType<typeof root>) {
  openTopLayerOverlays(container as unknown as ParentNode);
}

describe('top-layer overlays (HS2-Z9PQSC)', () => {
  it('acknowledges new episode content in an already-open overlay without repeating the same presentation', () => {
    const popup = overlay(),
      container = root([popup]);
    popup.presentationKey = 'first';
    open(container);
    open(container);
    expect(popup.dispatchEvent).toHaveBeenCalledTimes(1);
    popup.presentationKey = 'next';
    open(container);
    expect(popup.dispatchEvent).toHaveBeenCalledTimes(2);
    expect(popup.showPopover).toHaveBeenCalledTimes(1);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('opens marked, closed, connected overlays once and skips open or detached ones', () => {
    const closed = overlay(),
      alreadyOpen = overlay({ layer: 'popover' }),
      detached = overlay({ connected: false }),
      container = root([closed, alreadyOpen, detached]);
    open(container);
    open(container);
    expect(container.selectors[0]).toBe(`[${TOP_LAYER_OVERLAY_ATTRIBUTE}][popover]`);
    expect(closed.showPopover).toHaveBeenCalledTimes(1);
    expect(closed.dispatchEvent).toHaveBeenCalledTimes(1);
    expect(defined(closed.dispatchEvent.mock.calls[0])[0].type).toBe(TOP_LAYER_PRESENTED_EVENT);
    expect(alreadyOpen.showPopover).not.toHaveBeenCalled();
    expect(detached.showPopover).not.toHaveBeenCalled();
  });

  it('opens overlays that render after wiring, again after a remove-and-refill, and stops after disposal', () => {
    let notify: (() => void) | undefined;
    const observe = vi.fn(),
      disconnect = vi.fn(() => {
        notify = undefined;
      });
    vi.stubGlobal(
      'MutationObserver',
      class {
        constructor(callback: () => void) {
          notify = callback;
        }
        observe = observe;
        disconnect = disconnect;
      },
    );
    const container = root([]),
      dispose = wireTopLayerOverlays(container as unknown as HTMLElement),
      first = overlay();
    // A Web Awesome modal toggles only its host's `open` attribute, so the watcher observes it too.
    expect(observe).toHaveBeenCalledWith(container, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['open', TOP_LAYER_PRESENTATION_KEY_ATTRIBUTE],
    });
    container.overlays = [first];
    notify?.();
    expect(first.showPopover).toHaveBeenCalledTimes(1);
    const second = overlay();
    container.overlays = [second];
    notify?.();
    expect(second.showPopover).toHaveBeenCalledTimes(1);
    dispose();
    expect(disconnect).toHaveBeenCalledTimes(1);
    for (const listeners of container.listeners.values()) expect(listeners).toHaveLength(0);
    const third = overlay();
    container.overlays = [third];
    notify?.();
    expect(third.showPopover).not.toHaveBeenCalled();
  });
});

describe('top-layer overlays above modal dialogs (HS2-MAE27T)', () => {
  it('defers a permission lift while a shadow-root form field has focus, then lifts after focus leaves', async () => {
    vi.useFakeTimers();
    vi.stubGlobal(
      'MutationObserver',
      class {
        observe = vi.fn();
        disconnect = vi.fn();
      },
    );
    const popup = overlay({ dialog: true }),
      container = root([popup], [modalHost()]),
      input = { matches: (selector: string) => selector.includes('input'), isContentEditable: false },
      host = {
        matches: () => false,
        isContentEditable: false,
        shadowRoot: { activeElement: input },
      };
    container.ownerDocument.activeElement = host as unknown as Element;
    const dispose = wireTopLayerOverlays(container as unknown as HTMLElement);
    expect(popup.calls).toEqual([]);
    expect(popup.dispatchEvent).not.toHaveBeenCalled();
    container.dispatch('focusout', { composedPath: () => [input, host] });
    await vi.advanceTimersByTimeAsync(500);
    expect(popup.calls).toEqual([]);
    container.ownerDocument.activeElement = null;
    container.dispatch('focusout', { composedPath: () => [input, host] });
    open(container); // A DOM mutation must not bypass the blur delay.
    await vi.advanceTimersByTimeAsync(499);
    expect(popup.calls).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    expect(popup.calls).toEqual(['showModal', 'focus']);
    expect(popup.dispatchEvent).toHaveBeenCalledTimes(1);
    dispose();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('does not re-lift an existing popup over a newer modal while its text field is focused', () => {
    const popup = overlay({ dialog: true }),
      container = root([popup], [modalHost()]);
    open(container);
    const initialCalls = popup.calls.length;
    container.modals.push(modalHost({ kind: 'dialog' }));
    container.ownerDocument.activeElement = {
      matches: (selector: string) => selector.includes('textarea'),
      isContentEditable: false,
      shadowRoot: null,
    } as unknown as Element;
    open(container);
    expect(popup.calls).toHaveLength(initialCalls);
    container.ownerDocument.activeElement = null;
    open(container);
    expect(popup.calls.slice(initialCalls)).toEqual(['close', 'showModal', 'focus']);
  });

  it('finds open native and Web Awesome modal dialogs but never a marked overlay', () => {
    const lifted = overlay({ dialog: true, layer: 'modal' }),
      native = modalHost({ kind: 'dialog' }),
      drawer = modalHost({ kind: 'wa-drawer' }),
      closedNative = modalHost({ kind: 'dialog', modal: false }),
      container = root([lifted], [native, drawer, closedNative]);
    expect(openModalDialogs(container as unknown as ParentNode)).toEqual([native, drawer]);
    expect(container.selectors).toEqual(['dialog, wa-dialog[open], wa-drawer[open]']);
  });

  it('walks popover → modal → re-lifted modal → popover as modals open, stack, and close', () => {
    const popup = overlay({ dialog: true }),
      container = root([popup]);
    // No modal: an ordinary, non-blocking popover.
    open(container);
    expect(popup.layer).toBe('popover');
    // The Create ticket dialog opens: hide the popover and lift the popup as a modal above it.
    const composer = modalHost();
    container.modals = [composer];
    open(container);
    expect(popup.calls).toEqual(['showPopover', 'hidePopover', 'showModal', 'focus']);
    // Repeated mutations while the same modal stays open never re-lift (no focus churn).
    open(container);
    open(container);
    expect(popup.calls).toHaveLength(4);
    // A newer modal opens above the popup: close and re-lift so the popup stays topmost.
    const nested = modalHost({ kind: 'dialog' });
    container.modals = [composer, nested];
    open(container);
    expect(popup.calls.slice(4)).toEqual(['close', 'showModal', 'focus']);
    // The newer modal closes: the popup already sits above the remaining one.
    container.modals = [composer];
    open(container);
    expect(popup.calls).toHaveLength(7);
    // The last modal closes: return to a non-blocking popover.
    container.modals = [];
    open(container);
    expect(popup.calls.slice(7)).toEqual(['close', 'showPopover']);
    expect(popup.layer).toBe('popover');
    // Empty-then-refill: a fresh modal lifts the popup again rather than trusting the stale record.
    container.modals = [modalHost()];
    open(container);
    expect(popup.calls.slice(9)).toEqual(['hidePopover', 'showModal', 'focus']);
  });

  it('lifts a popup that first renders while a modal is already open, without a popover detour', () => {
    const popup = overlay({ dialog: true }),
      container = root([popup], [modalHost()]);
    open(container);
    expect(popup.calls).toEqual(['showModal', 'focus']);
  });

  it('opens a non-modal popup inert so it never takes focus, then restores its inert state (HS2-HZK70N)', () => {
    const popup = overlay({ dialog: true }),
      alreadyInert = overlay({ dialog: true }),
      container = root([popup, alreadyInert]);
    alreadyInert.inert = true;
    open(container);
    expect(popup.calls).toEqual(['showPopover']);
    expect(popup.inertAtShow).toEqual([true]);
    expect(popup.inert).toBe(false);
    expect(alreadyInert.inertAtShow).toEqual([true]);
    expect(alreadyInert.inert).toBe(true);
    expect(popup.focus).not.toHaveBeenCalled();
  });

  it('keeps a non-dialog overlay a popover even over a modal', () => {
    const magnified = overlay(),
      container = root([magnified], [modalHost()]);
    open(container);
    expect(magnified.layer).toBe('popover');
    expect(container.selectors).toEqual([`[${TOP_LAYER_OVERLAY_ATTRIBUTE}][popover]`]);
  });

  it('reopens after Web Awesome lifecycle events and a forced close, and blocks Escape cancel', async () => {
    vi.stubGlobal(
      'MutationObserver',
      class {
        observe = vi.fn();
        disconnect = vi.fn();
      },
    );
    const popup = overlay({ dialog: true }),
      container = root([popup]),
      dispose = wireTopLayerOverlays(container as unknown as HTMLElement);
    expect(popup.layer).toBe('popover');
    // `wa-show` fires just before Web Awesome calls showModal(); the lift waits until `wa-after-show`,
    // once the opening modal's focus has settled (HS2-JT66F9).
    const composer = modalHost();
    container.modals = [composer];
    container.dispatch('wa-show', { type: 'wa-show', target: composer });
    await Promise.resolve();
    expect(popup.layer).toBe('popover');
    container.dispatch('wa-after-show', { type: 'wa-after-show', target: composer });
    expect(popup.layer).toBe('popover');
    await Promise.resolve();
    expect(popup.layer).toBe('modal');
    const cancelOverlay = { target: popup, preventDefault: vi.fn() },
      cancelOther = { target: { hasAttribute: () => false }, preventDefault: vi.fn() };
    container.dispatch('cancel', cancelOverlay);
    container.dispatch('cancel', cancelOther);
    expect(cancelOverlay.preventDefault).toHaveBeenCalledTimes(1);
    expect(cancelOther.preventDefault).not.toHaveBeenCalled();
    // A forced close (repeated Escape) still reopens the popup above the modal.
    popup.layer = 'closed';
    container.dispatch('close');
    await Promise.resolve();
    expect(popup.layer).toBe('modal');
    // The modal finishes hiding: back to a popover.
    container.modals = [];
    container.dispatch('wa-after-hide', { type: 'wa-after-hide', target: composer });
    await Promise.resolve();
    expect(popup.layer).toBe('popover');
    dispose();
    vi.unstubAllGlobals();
  });
});

describe('top-layer overlays above an opening Web Awesome modal (HS2-JT66F9)', () => {
  const opening = () => {
    vi.stubGlobal(
      'MutationObserver',
      class {
        observe = vi.fn();
        disconnect = vi.fn();
      },
    );
    const popup = overlay({ dialog: true }),
      container = root([popup]),
      dispose = wireTopLayerOverlays(container as unknown as HTMLElement),
      composer = modalHost();
    container.modals = [composer];
    container.dispatch('wa-show', { type: 'wa-show', target: composer });
    return { popup, container, composer, dispose };
  };
  const titleField = {
    matches: (selector: string) => selector.includes('input'),
    isContentEditable: false,
    shadowRoot: null,
  } as unknown as Element;

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('waits out WebKit focusing the Close button first, then defers to the autofocused title', async () => {
    vi.useFakeTimers();
    const { popup, container, composer, dispose } = opening();
    // WebKit: showModal() focused the shadow Close button, and DOM mutations keep arriving.
    container.ownerDocument.activeElement = { matches: () => false, shadowRoot: null } as unknown as Element;
    await Promise.resolve();
    open(container);
    expect(popup.calls).toEqual(['showPopover']);
    // Web Awesome focuses the title, then finishes opening: still deferred while it is edited.
    container.ownerDocument.activeElement = titleField;
    container.dispatch('wa-after-show', { type: 'wa-after-show', target: composer });
    await Promise.resolve();
    expect(popup.calls).toEqual(['showPopover']);
    // Editing focus leaves: the popup lifts after the blur delay.
    container.ownerDocument.activeElement = null;
    container.dispatch('focusout', { composedPath: () => [titleField] });
    await vi.advanceTimersByTimeAsync(500);
    expect(popup.calls).toEqual(['showPopover', 'hidePopover', 'showModal', 'focus']);
    dispose();
  });

  it('lifts once a modal without an editing field finishes opening', async () => {
    const { popup, container, composer, dispose } = opening();
    await Promise.resolve();
    expect(popup.layer).toBe('popover');
    container.dispatch('wa-after-show', { type: 'wa-after-show', target: composer });
    await Promise.resolve();
    expect(popup.layer).toBe('modal');
    dispose();
  });

  it('never strands the popup when a modal hides before it finished opening, and reopens cleanly', async () => {
    const { popup, container, composer, dispose } = opening();
    await Promise.resolve();
    container.modals = [];
    container.dispatch('wa-after-hide', { type: 'wa-after-hide', target: composer });
    await Promise.resolve();
    expect(popup.layer).toBe('popover');
    // The same modal opens again without a fresh wa-show: nothing remembers the abandoned opening.
    container.modals = [composer];
    open(container);
    expect(popup.layer).toBe('modal');
    dispose();
  });

  it('ignores an opening popup control that is not one of the open modals', async () => {
    const { popup, container, composer, dispose } = opening();
    container.dispatch('wa-after-show', { type: 'wa-after-show', target: composer });
    await Promise.resolve();
    expect(popup.layer).toBe('modal');
    // A select inside the modal opens its listbox with its own wa-show: no re-lift and no deferral.
    const calls = popup.calls.length;
    container.dispatch('wa-show', { type: 'wa-show', target: { localName: 'wa-select' } });
    await Promise.resolve();
    expect(popup.calls).toHaveLength(calls);
    expect(popup.layer).toBe('modal');
    dispose();
  });
});

describe('Escape over a lifted overlay (HS2-S8K9BG)', () => {
  function key(init: { key?: string; isComposing?: boolean } = {}) {
    return {
      key: init.key ?? 'Escape',
      isComposing: init.isComposing ?? false,
      preventDefault: vi.fn(),
      stopPropagation: vi.fn(),
    };
  }
  function withDismiss(element: FakeOverlay) {
    const dismiss = { click: vi.fn() },
      selectors: string[] = [];
    Object.assign(element, {
      querySelector: (selector: string) => {
        selectors.push(selector);
        return dismiss;
      },
    });
    return { dismiss, selectors };
  }
  const dismissKey = (container: ReturnType<typeof root>, event: ReturnType<typeof key>) =>
    dismissLiftedOverlay(container as unknown as ParentNode, event as unknown as KeyboardEvent);

  it('swallows Escape and activates the dismiss control of the topmost lifted overlay', () => {
    const below = overlay({ dialog: true, layer: 'modal' }),
      top = overlay({ dialog: true, layer: 'modal' }),
      belowDismiss = withDismiss(below),
      topDismiss = withDismiss(top),
      event = key();
    expect(dismissKey(root([below, top]), event)).toBe(true);
    // Stopped before Web Awesome's document handler closes the modal beneath, and before `cancel`.
    expect(event.preventDefault).toHaveBeenCalledTimes(1);
    expect(event.stopPropagation).toHaveBeenCalledTimes(1);
    expect(topDismiss.selectors).toEqual([`[${TOP_LAYER_DISMISS_ATTRIBUTE}]`]);
    expect(topDismiss.dismiss.click).toHaveBeenCalledTimes(1);
    expect(belowDismiss.dismiss.click).not.toHaveBeenCalled();
  });

  it('still swallows Escape for a lifted overlay without a dismiss control', () => {
    const lifted = overlay({ dialog: true, layer: 'modal' }),
      event = key();
    Object.assign(lifted, { querySelector: () => null });
    expect(dismissKey(root([lifted]), event)).toBe(true);
    expect(event.stopPropagation).toHaveBeenCalledTimes(1);
  });

  it('leaves Escape alone when no overlay is lifted, and other keys or IME composition always', () => {
    const popover = overlay({ dialog: true, layer: 'popover' }),
      { dismiss } = withDismiss(popover),
      idle = key();
    // A plain popover never blocks a modal, so Escape still closes whatever modal is open.
    expect(dismissKey(root([popover]), idle)).toBe(false);
    expect(idle.preventDefault).not.toHaveBeenCalled();
    expect(idle.stopPropagation).not.toHaveBeenCalled();
    const lifted = overlay({ dialog: true, layer: 'modal' }),
      liftedDismiss = withDismiss(lifted),
      enter = key({ key: 'Enter' }),
      composing = key({ isComposing: true });
    expect(dismissKey(root([lifted]), enter)).toBe(false);
    expect(dismissKey(root([lifted]), composing)).toBe(false);
    expect(composing.stopPropagation).not.toHaveBeenCalled();
    expect(dismiss.click).not.toHaveBeenCalled();
    expect(liftedDismiss.dismiss.click).not.toHaveBeenCalled();
  });

  it('routes keydown through a capture listener and removes it on disposal', () => {
    vi.stubGlobal(
      'MutationObserver',
      class {
        observe = vi.fn();
        disconnect = vi.fn();
      },
    );
    const lifted = overlay({ dialog: true, layer: 'modal' }),
      { dismiss } = withDismiss(lifted),
      container = root([lifted], [modalHost()]),
      dispose = wireTopLayerOverlays(container as unknown as HTMLElement);
    expect(container.addEventListener).toHaveBeenCalledWith('keydown', expect.any(Function), true);
    container.dispatch('keydown', key());
    expect(dismiss.click).toHaveBeenCalledTimes(1);
    dispose();
    expect(container.removeEventListener).toHaveBeenCalledWith('keydown', expect.any(Function), true);
    container.dispatch('keydown', key());
    expect(dismiss.click).toHaveBeenCalledTimes(1);
    vi.unstubAllGlobals();
  });
});

describe('a pointer press that focuses a scrolled overlay (HS2-RT2K4V)', () => {
  function scroller(top: number) {
    return { scrollTop: top, scrollLeft: 4 } as unknown as Element & { scrollTop: number; scrollLeft: number };
  }
  function inside(popup: Element | null) {
    return { closest: vi.fn((selector: string) => (selector === `[${TOP_LAYER_OVERLAY_ATTRIBUTE}]` ? popup : null)) };
  }

  it('remembers the scroll of the overlay a press lands in, and nothing outside one', () => {
    const popup = scroller(60);
    expect(overlayScrollAtPress(inside(popup) as unknown as EventTarget)).toEqual({ overlay: popup, top: 60, left: 4 });
    expect(overlayScrollAtPress(inside(null) as unknown as EventTarget)).toBeUndefined();
    expect(overlayScrollAtPress(null)).toBeUndefined();
    expect(overlayScrollAtPress({} as EventTarget)).toBeUndefined();
  });

  it('restores that scroll only when the press focuses the overlay itself', () => {
    const popup = scroller(60),
      pressed = overlayScrollAtPress(inside(popup) as unknown as EventTarget);
    popup.scrollTop = 0;
    popup.scrollLeft = 0;
    expect(restorePressedOverlayScroll(pressed, { localName: 'button' } as unknown as EventTarget)).toBe(false);
    expect(popup.scrollTop).toBe(0);
    expect(restorePressedOverlayScroll(undefined, popup)).toBe(false);
    expect(restorePressedOverlayScroll(pressed, popup)).toBe(true);
    expect([popup.scrollTop, popup.scrollLeft]).toEqual([60, 4]);
  });

  it('wires press, release, cancel, and focus through capture listeners and removes them on disposal', () => {
    vi.stubGlobal(
      'MutationObserver',
      class {
        observe = vi.fn();
        disconnect = vi.fn();
      },
    );
    const container = root([]),
      dispose = wireTopLayerOverlays(container as unknown as HTMLElement),
      popup = scroller(60),
      press = { target: inside(popup) };
    for (const type of ['pointerdown', 'pointerup', 'pointercancel', 'focusin'])
      expect(container.addEventListener).toHaveBeenCalledWith(type, expect.any(Function), true);
    // WebKit: the press focuses the overlay, which reset its scroll; the offset comes back.
    container.dispatch('pointerdown', press);
    popup.scrollTop = 0;
    container.dispatch('focusin', { target: popup });
    expect(popup.scrollTop).toBe(60);
    // The press is spent: a later focus of the overlay (the watcher's own lift) keeps its scroll.
    popup.scrollTop = 10;
    container.dispatch('focusin', { target: popup });
    expect(popup.scrollTop).toBe(10);
    // Chromium focuses the button, the release ends the press, and a later overlay focus is untouched.
    popup.scrollTop = 60;
    container.dispatch('pointerdown', press);
    container.dispatch('focusin', { target: { localName: 'button' } });
    container.dispatch('pointerup', {});
    popup.scrollTop = 0;
    container.dispatch('focusin', { target: popup });
    expect(popup.scrollTop).toBe(0);
    // A cancelled press ends the same way.
    popup.scrollTop = 60;
    container.dispatch('pointerdown', press);
    container.dispatch('pointercancel', {});
    popup.scrollTop = 0;
    container.dispatch('focusin', { target: popup });
    expect(popup.scrollTop).toBe(0);
    dispose();
    for (const type of ['pointerdown', 'pointerup', 'pointercancel', 'focusin'])
      expect(container.removeEventListener).toHaveBeenCalledWith(type, expect.any(Function), true);
    container.dispatch('pointerdown', press);
    container.dispatch('focusin', { target: popup });
    expect(popup.scrollTop).toBe(0);
    vi.unstubAllGlobals();
  });
});
