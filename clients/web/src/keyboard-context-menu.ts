import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import {
  contextMenuAnchor,
  type ContextMenuPosition,
  type MenuTrigger,
  menuTriggerAnchor,
} from './context-menu-position';

/** The context-menu key, or Shift+F10 where a keyboard has none (macOS). */
export const isContextMenuKey = (event: Pick<KeyboardEvent, 'key' | 'shiftKey'>) =>
  event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10');

/** A text field keeps its own Shift+F10 (an editor's or a terminal's), so no surface menu takes it. */
const EDITABLE = 'input, textarea, select, [contenteditable=""], [contenteditable="true"]';

/** Whether an event target is an element (checked by shape, so DOM-free unit doubles work too). */
const isElement = (value: EventTarget | null): value is Element =>
  typeof (value as Partial<Element> | null)?.closest === 'function';

/** The element a key pressed inside `target` came from: the focused control, or `target` itself. */
export function keyboardMenuFocus(target: HTMLElement, event: Pick<KeyboardEvent, 'target'>): HTMLElement {
  const pressed = event.target;
  return isElement(pressed) && target.contains(pressed) ? (pressed as HTMLElement) : target;
}

/**
 * The anchor of a keyboard-opened menu: below the focused element at its leading edge (above it when the
 * menu does not fit there), with that element as the opener Kerf returns focus to on dismissal.
 */
export function keyboardMenuTrigger(
  target: HTMLElement,
  event: Pick<KeyboardEvent, 'target'>,
): ContextMenuPosition & { trigger: MenuTrigger } {
  return menuTriggerAnchor(keyboardMenuFocus(target, event), 'start');
}

/**
 * The anchor of a keyboard-opened menu whose control starts at the viewport edge: the viewport point at
 * the focused element's leading bottom corner, as a right-click menu opens at its pointer (HS2-7JYX6T).
 *
 * Kerf keeps a popup 10 px inside the viewport. Anchored to a control's box (`keyboardMenuTrigger`), a
 * `bottom-start` menu whose control starts closer to the edge than that flips its alignment and lines up
 * with the control's trailing edge, a whole menu width away (KF-449TPE). At a point, Kerf shifts it the
 * few pixels instead, so it opens at the leading edge. Like a right-click menu it then stays put while the
 * page scrolls, and it opens above the point when there is no room below. The focused control is still
 * the named opener, so it takes focus back on dismissal.
 *
 * Interim until KF-449TPE ships; then these surfaces return to `keyboardMenuTrigger`.
 */
export function keyboardMenuPoint(
  target: HTMLElement,
  event: Pick<KeyboardEvent, 'target'>,
): ContextMenuPosition & { trigger: MenuTrigger } {
  const element = keyboardMenuFocus(target, event),
    rect = element.getBoundingClientRect();
  // The opener is named explicitly: a menu Kerf re-opens after a re-render no longer sees it as focused.
  return {
    ...contextMenuAnchor(rect.left, rect.bottom),
    trigger: { element, placement: 'bottom-start', anchor: 'point' },
  };
}

/**
 * Open the menu of `target`, the element matching the wired selector around the focused element. Return
 * `false` when the target offers no menu here, so the key keeps its default and another handler may take it.
 */
export type KeyboardContextMenuOpen = (target: HTMLElement, event: KeyboardEvent) => boolean;

/**
 * Open a surface's context menu from Shift+F10 or the context-menu key (HS2-QF2D1F, HS2-PR3HXJ).
 *
 * WebKit on macOS, and so the Mac app, fires no `contextmenu` event for a key, so a surface that opens
 * its menu only from `contextmenu` is unreachable from the keyboard there. This delegates `keydown` on
 * `selector` under `root` and calls `open`, which uses the surface's own menu path and anchors the menu
 * to the focused element (usually `menuTriggerAnchor(target, 'start')`).
 *
 * Chromium may also send its own `contextmenu` for the same key, on key down or key up and to whatever
 * then has focus. Until the next key or pointer press, that event only suppresses the browser menu: it
 * is stopped at the document in the capture phase, before any surface handler can open a second menu.
 * A key the wired surface did not take, or one another handler already took, leaves everything alone,
 * and a key in a text field (an editor, a terminal) or inside an open context menu is never taken.
 *
 * Interim app-side helper until Kerf ships a shared keyboard context-menu trigger (KF-0EKJS5).
 */
export function wireKeyboardContextMenu(root: HTMLElement, selector: string, open: KeyboardContextMenuOpen) {
  const lifetime = createScope();
  let keyed = false;
  // The echo guard listens on the page's document, where a key-up `contextmenu` can reach the opened menu.
  // A detached test double without a document has no browser echo to guard against.
  const owner = root.ownerDocument as Document | null | undefined;
  if (owner) {
    const options = { capture: true, signal: lifetime.signal };
    // Any later key or pointer press ends the window in which a browser `contextmenu` is the key's echo.
    const release = () => {
      keyed = false;
    };
    owner.addEventListener('keydown', release, options);
    owner.addEventListener('pointerdown', release, options);
    owner.addEventListener('mousedown', release, options);
    owner.addEventListener(
      'contextmenu',
      (event) => {
        if (!keyed) return;
        keyed = false;
        event.preventDefault();
        event.stopImmediatePropagation();
      },
      options,
    );
  }
  lifetime.add(
    delegate(root, 'keydown', selector, (event, target) => {
      const keyboard = event as KeyboardEvent;
      if (keyboard.defaultPrevented || !isContextMenuKey(keyboard)) return;
      // A text field keeps its own Shift+F10 (an editor's or a terminal's).
      if (isElement(keyboard.target) && keyboard.target.closest(EDITABLE)) return;
      // An open menu's own keys stay its own, even where its root repeats the surface's identity.
      if (target.closest('[data-context-menu]')) return;
      if (!open(target as HTMLElement, keyboard)) return;
      keyboard.preventDefault();
      keyed = true;
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
