import { INSPECTOR_AND_EDITOR_ACTIONS } from './interaction-attrs/inspector-and-editor';

/**
 * Kerf's public toast-region offset (KF-9NQ3Q6): while it is set on the document root, new and shown
 * toasts rise above a fixed bottom strip by that much (HS2-E4F1WM).
 */
export const TOAST_CLEARANCE_PROPERTY = '--kui-overlay-toast-offset-block-end';

/** The parts of the toast stack host and of an obstacle element the clearance reads or writes. */
export interface ToastClearanceHost {
  readonly style: Pick<CSSStyleDeclaration, 'setProperty' | 'removeProperty'>;
}
export interface ToastObstacle {
  readonly isConnected: boolean;
  getBoundingClientRect(): { readonly top: number; readonly height: number };
}

export interface ToastClearanceEnvironment<Obstacle extends ToastObstacle = Element> {
  /** The bottom-anchored surface a toast must stay above while it is on screen, if any. */
  findObstacle: () => Obstacle | null;
  viewportHeight: () => number;
  observeResize: (callback: () => void) => { observe(target: Obstacle): void; disconnect(): void };
  clearConflict?: (base: number, current: number) => number;
}

// The obstacle's own size and the window's size both move its top edge: the restore button keeps its
// size but follows the viewport's bottom edge when the window resizes (HS2-T90WCZ).
const browserEnvironment = (findObstacle: () => Element | null): ToastClearanceEnvironment => ({
  findObstacle,
  viewportHeight: () => window.innerHeight,
  observeResize: (callback) => {
    const observer = new ResizeObserver(callback);
    window.addEventListener('resize', callback);
    return {
      observe: (target) => {
        observer.observe(target);
      },
      disconnect: () => {
        observer.disconnect();
        window.removeEventListener('resize', callback);
      },
    };
  },
});

/**
 * Keep the bottom-placed toast stack clear of a bottom control, such as the media gallery's footer
 * with its zoom and markup toolbars (HS2-DSW9TY) or the terminal drawer's restore button (HS2-T90WCZ). While a toast shows, the stack's
 * bottom edge follows the measured top of that strip — including when the strip changes height, as it
 * does when markup finishes — and returns to the viewport edge once the strip is gone.
 */
export function createToastClearance<Obstacle extends ToastObstacle = Element>(
  host: ToastClearanceHost,
  environment: ToastClearanceEnvironment<Obstacle>,
) {
  let target: Obstacle | undefined;
  let observer: ReturnType<ToastClearanceEnvironment<Obstacle>['observeResize']> | undefined;
  let current = 0;
  const apply = () => {
    const rect = target?.isConnected ? target.getBoundingClientRect() : undefined;
    const base = rect && rect.height > 0 ? Math.max(0, Math.round(environment.viewportHeight() - rect.top)) : 0;
    current = environment.clearConflict?.(base, current) ?? base;
    if (current > 0) host.style.setProperty(TOAST_CLEARANCE_PROPERTY, `${current}px`);
    else host.style.removeProperty(TOAST_CLEARANCE_PROPERTY);
  };
  const stop = () => {
    observer?.disconnect();
    observer = undefined;
    target = undefined;
    current = 0;
    host.style.removeProperty(TOAST_CLEARANCE_PROPERTY);
  };
  return {
    /** A toast is (still) showing: find the current obstacle, follow its size, and clear it now. */
    track() {
      const next = environment.findObstacle() ?? undefined;
      if (next !== target) {
        observer?.disconnect();
        observer = undefined;
        target = next;
        if (target) {
          observer = environment.observeResize(apply);
          observer.observe(target);
        }
      }
      apply();
    },
    /** No toast shows: stop observing and return the stack to the viewport edge. */
    stop,
  };
}

/** The media gallery's full-width footer strip with its zoom and markup toolbars (HS2-DSW9TY). */
export const GALLERY_FOOTER_SELECTOR = '[data-component="attachment-gallery"] .attachment-gallery__footer';
/**
 * The collapsed terminal drawer's restore toolbar in the Workbench's bottom-end corner (HS2-T90WCZ).
 * Its app-owned theme wrapper is `display: contents`, so the toolbar inside it is what takes space.
 */
export const TERMINAL_DRAWER_RESTORE_SELECTOR = '.app-shell__restore-control-theme > *';

/**
 * The bottom-anchored surface a showing toast must clear. The open media gallery's footer wins, since
 * the modal gallery covers everything beneath it; otherwise the collapsed terminal drawer's round
 * restore button, which shares the toast's bottom-end corner and would cover its first words.
 */
export function findToastObstacle<Obstacle>(root: { querySelector(selector: string): Obstacle | null }) {
  return root.querySelector(GALLERY_FOOTER_SELECTOR) ?? root.querySelector(TERMINAL_DRAWER_RESTORE_SELECTOR);
}

type Bounds = Pick<DOMRectReadOnly, 'top' | 'right' | 'bottom' | 'left' | 'height'>;

/** Keep the compact reader's conflict clear of the app toast (HS2-TDXW0B). Compare at the
 * usual drawer clearance even after lifting the toast, so its own movement cannot undo the lift.
 */
export function compactConflictToastClearance(
  toast: Bounds,
  conflict: Bounds,
  viewportHeight: number,
  base: number,
  current: number,
): number {
  const shift = current - base;
  if (
    !toast.height ||
    conflict.top < toast.height ||
    conflict.top >= toast.bottom + shift ||
    conflict.bottom <= toast.top + shift ||
    conflict.left >= toast.right ||
    conflict.right <= toast.left
  )
    return base;
  return Math.max(base, Math.ceil(viewportHeight - conflict.top));
}

const ACTIVE_COMPACT_READER =
  '#app-compact-navigation [data-nav-active="true"]:not([data-nav-exiting]) [data-reader-part="content"][data-reader-active="true"]';
const TICKET_CONFLICT = '[data-component="ticket-field-conflict"]';

/** Measure bottom controls and, while a toast is up, follow the compact reader as it scrolls or
 * renders a conflict. The modal gallery has its own controls and takes precedence. `toastElement` is
 * the shown toast, if any; Kerf moves it into an open modal dialog (KF-9NQ3Q6). `host` carries the
 * offset: the document root in the app.
 */
export function createBrowserToastClearance(
  host: ToastClearanceHost,
  findObstacle: () => Element | null,
  toastElement: () => HTMLElement | undefined = () => undefined,
) {
  const clearance = createToastClearance(host, {
    ...browserEnvironment(findObstacle),
    clearConflict(base, current) {
      const shown = toastElement();
      if (!shown?.isConnected || shown.closest('dialog')) return base;
      const conflict = document.querySelector(`${ACTIVE_COMPACT_READER} ${TICKET_CONFLICT}`);
      const toast = shown.getBoundingClientRect();
      if (!conflict?.getClientRects().length) return base;
      const card = conflict.getBoundingClientRect();
      // A long card can extend above the scrollport. Keep its choices clear even when there is
      // no room to place the whole toast above the card.
      const actionsTop =
        card.top < toast.height
          ? conflict
              .querySelector(INSPECTOR_AND_EDITOR_ACTIONS.acceptRemoteTicketField.selector)
              ?.getBoundingClientRect().top
          : undefined;
      return compactConflictToastClearance(
        toast,
        { top: actionsTop ?? card.top, bottom: card.bottom, left: card.left, right: card.right, height: card.height },
        window.innerHeight,
        base,
        current,
      );
    },
  });
  let frame: number | undefined;
  let observer: MutationObserver | undefined;
  const remeasure = () => {
    frame ??= window.requestAnimationFrame(() => {
      frame = undefined;
      clearance.track();
    });
  };
  return {
    track() {
      clearance.track();
      // Without a document (node unit tests) there is nothing to observe.
      if (observer || typeof document === 'undefined') return;
      observer = new MutationObserver(remeasure);
      // A modal dialog opening or closing under a shown toast changes what it must clear, such as the
      // media gallery's footer (HS2-DSW9TY, HS2-M2G31B).
      observer.observe(document.body, { subtree: true, attributes: true, attributeFilter: ['open'] });
      const navigation = document.getElementById('app-compact-navigation');
      if (navigation)
        observer.observe(navigation, {
          childList: true,
          subtree: true,
          attributes: true,
          attributeFilter: ['data-reader-active'],
        });
      window.addEventListener('scroll', remeasure, { capture: true, passive: true });
      window.addEventListener('resize', remeasure);
    },
    stop() {
      observer?.disconnect();
      observer = undefined;
      if (frame !== undefined) window.cancelAnimationFrame(frame);
      frame = undefined;
      window.removeEventListener('scroll', remeasure, true);
      window.removeEventListener('resize', remeasure);
      clearance.stop();
    },
  };
}
