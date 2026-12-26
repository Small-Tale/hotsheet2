import { closedPopupMenuRoot, isPopupMenuOpen, openPopupMenu, openPopupMenuAt } from '@kerfjs/ui/popup-menu';

export interface ContextMenuPosition {
  x: number;
  y: number;
}

/** Which edge of its button a button-opened menu lines up with: the leading or the trailing edge. */
export type MenuTriggerAlign = 'start' | 'end';

/**
 * The button a context-mode menu was opened from (HS2-52JZA3). Kerf anchors the menu to the button's
 * box (`anchorTo: 'opener'`, KF-RBCV74): below it when the menu fits there, above it only when it does
 * not, and back to the button for focus on dismissal. The app estimates no menu size.
 */
export interface MenuTrigger {
  readonly element: HTMLElement;
  readonly placement: 'bottom-start' | 'bottom-end';
}

/** Menu state that may name the button it was opened from. */
export interface TriggeredMenuState extends ContextMenuPosition {
  readonly trigger?: MenuTrigger;
}

/**
 * The anchor fields of a menu opened from `element`: the button itself, and the corner of its bottom
 * edge the menu lines up with as the point Kerf falls back to if the button leaves the DOM.
 */
export function menuTriggerAnchor(
  element: HTMLElement,
  align: MenuTriggerAlign = 'end',
): ContextMenuPosition & { trigger: MenuTrigger } {
  const rect = element.getBoundingClientRect();
  return {
    ...contextMenuAnchor(align === 'end' ? rect.right : rect.left, rect.bottom),
    trigger: { element, placement: align === 'end' ? 'bottom-end' : 'bottom-start' },
  };
}

/**
 * The button that opens a button-triggered Kerf PopupMenu, from the menu's root: its native trigger,
 * which Kerf renders as the root's own `button[aria-haspopup="menu"]`. A command chosen from an
 * overflow menu that opens another menu anchors to this button, because the item it was chosen from
 * closes with its menu and leaves an empty box at the window's corner (HS2-2EHATQ). Interim until
 * Kerf names the trigger itself (KF-RD0MQA).
 */
export function popupMenuTrigger(menuRoot: Element): HTMLElement | undefined {
  return menuRoot.querySelector<HTMLElement>(':scope > button[aria-haspopup="menu"]') ?? undefined;
}

function triggerOf(state: unknown): (ContextMenuPosition & { trigger: MenuTrigger }) | undefined {
  if (typeof state !== 'object' || state === null || !('trigger' in state)) return undefined;
  const candidate = state as TriggeredMenuState;
  return candidate.trigger ? { x: candidate.x, y: candidate.y, trigger: candidate.trigger } : undefined;
}

export function viewportSafePointerPosition(
  x: number,
  y: number,
  viewportWidth: number,
  viewportHeight: number,
  edgeInset = 0,
): ContextMenuPosition {
  // A synthetic or keyboard-originated event can lack pointer coordinates; Kerf's context anchor
  // rejects non-finite points, so fall back to the viewport origin (HS2-H4JZDQ).
  const clamp = (value: number, max: number) => {
    if (!Number.isFinite(value)) return 0;
    const inset = Math.min(edgeInset, max / 2);
    return Math.max(inset, Math.min(value, max - inset));
  };
  return { x: clamp(x, viewportWidth), y: clamp(y, viewportHeight) };
}

/** The Kerf PopupMenu root a context-mode menu renders (`data-context-menu` names the surface). */
export type ContextPopupMenuElement = HTMLElement;

/**
 * Open the context-mode Kerf PopupMenu that a menu signal has just rendered. The menu carries its
 * own viewport `anchor` (KF-FXGW0C, HS2-H4JZDQ), and the app owns the open state (the menu exists
 * only while its signal is set), so this only calls Kerf's `openPopupMenu` once the element is in
 * the DOM: now if the render was synchronous, else after the microtask/frame Kerf uses to morph
 * (HS2-2EHD8R).
 */
export function revealContextPopupMenu(
  surface: string,
  state?: unknown,
  root: ParentNode = document,
  attempts = 3,
): void {
  const menu = root.querySelector<ContextPopupMenuElement>(`[data-context-menu="${surface}"]`);
  if (menu) {
    if (!isPopupMenuOpen(menu)) openContextPopupMenu(menu, state);
    return;
  }
  if (attempts <= 0) return;
  const retry = () => {
    revealContextPopupMenu(surface, state, root, attempts - 1);
  };
  if (attempts === 3) queueMicrotask(retry);
  else requestAnimationFrame(retry);
}

/**
 * Open one rendered context-mode PopupMenu. A menu whose `state` names a `trigger` button opens
 * anchored to that button's box, below it when it fits (HS2-52JZA3); any other menu opens at the
 * `anchor` point it was rendered with, as a right-click or long-press menu does.
 */
export function openContextPopupMenu(menu: ContextPopupMenuElement, state?: unknown): void {
  const triggered = triggerOf(state);
  if (triggered)
    openPopupMenuAt(menu, triggered.x, triggered.y, {
      placement: triggered.trigger.placement,
      opener: triggered.trigger.element,
      anchorTo: 'opener',
    });
  else openPopupMenu(menu);
}

/** Keep a context popup opened from a persistent trigger at its click anchor while
 * the view morphs. Unlike signal-owned context menus, the trigger and menu remain
 * mounted after dismissal, so the menu's closing `toggle` ends this observation. */
export function maintainContextPopupMenuAnchor(
  selector: string,
  position: ContextMenuPosition,
  isCurrent: () => boolean,
  root: ParentNode = document,
): () => void {
  let current: ContextPopupMenuElement | null = null;
  let active = true;
  let anchoredStyle: string | null = null;
  const stop = () => {
    if (!active) return;
    active = false;
    observer.disconnect();
    document.removeEventListener('toggle', onHide, true);
  };
  const onHide = (event: Event) => {
    if (current?.isConnected && closedPopupMenuRoot(event) === current) stop();
  };
  const reanchor = () => {
    if (!isCurrent()) {
      stop();
      return;
    }
    const menu = root.querySelector<ContextPopupMenuElement>(selector);
    if (!menu) return;
    if (menu === current && !isPopupMenuOpen(menu)) {
      stop();
      return;
    }
    if (menu !== current || menu.getAttribute('style') !== anchoredStyle) {
      current = menu;
      openPopupMenuAt(menu, position.x, position.y);
      anchoredStyle = menu.getAttribute('style');
    }
  };
  const observer = new MutationObserver(reanchor);
  observer.observe(document.body, { childList: true, attributes: true, attributeFilter: ['style'], subtree: true });
  document.addEventListener('toggle', onHide, true);
  reanchor();
  return stop;
}

/** A ticket update can replace a live menu's host or re-render it at a new anchor. Kerf renders
 * the anchor into the menu's inline style (KF-FXGW0C), so a morph restores it with the host; open
 * a replacement host or re-anchored menu and forget hosts after dismissal (HS2-S1EE53). */
const anchoredStyles = new WeakMap<ContextPopupMenuElement, string | null>();

export function reanchorReplacedContextPopupMenus(
  activeSurfaces: readonly string[],
  opened: Map<string, ContextPopupMenuElement>,
  root: ParentNode = document,
  stateOf: (surface: string) => unknown = () => undefined,
): void {
  for (const surface of opened.keys()) if (!activeSurfaces.includes(surface)) opened.delete(surface);
  for (const surface of activeSurfaces) {
    const menu = root.querySelector<ContextPopupMenuElement>(`[data-context-menu="${surface}"]`);
    if (!menu) continue;
    if (opened.get(surface) === menu && anchoredStyles.get(menu) === menu.getAttribute('style')) continue;
    opened.set(surface, menu);
    openContextPopupMenu(menu, stateOf(surface));
    anchoredStyles.set(menu, menu.getAttribute('style'));
  }
}

/** The `anchor` for a context-mode Kerf PopupMenu. Kerf rejects non-finite points, and a synthetic or
 * keyboard-originated event can lack pointer coordinates, so those fall back to 0 (HS2-H4JZDQ). */
export function contextMenuAnchor(x: number, y: number): ContextMenuPosition {
  return { x: Number.isFinite(x) ? x : 0, y: Number.isFinite(y) ? y : 0 };
}
