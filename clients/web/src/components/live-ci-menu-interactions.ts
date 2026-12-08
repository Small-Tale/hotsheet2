import { delegate, effect, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type CiClearTarget, ciClearTargetOf } from '../ci-presentation';
import { revealContextPopupMenu, viewportSafePointerPosition } from '../context-menu-position';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { wireContextMenuDismissal } from './context-menu-dismissal';
import type { LiveCiMenuState } from './live-ci-context-menu';

/** The Live CI context menu's state and its one action (HS2-7PSBHQ). */
export interface LiveCiMenuBindings {
  readonly menu: Signal<LiveCiMenuState | undefined>;
  /** Forget one stored run; the server's live-state push then removes its chip or row. */
  readonly clear: (target: CiClearTarget) => Promise<void> | void;
}

/** The context-menu key, or Shift+F10 where a keyboard has none (macOS). */
export const isContextMenuKey = (event: Pick<KeyboardEvent, 'key' | 'shiftKey'>) =>
  event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10');

/** A press that opens a context menu: the secondary button, or Control with the primary on macOS. */
export const isSecondaryPress = (event: Pick<MouseEvent, 'button' | 'ctrlKey'>) =>
  event.button === 2 || (event.button === 0 && event.ctrlKey);

/** The section the menu opens on, and the elements that name a shown run. */
const SECTION = '[data-component="project-live-section"]';
const RUN = '[data-ci-clear-checkout]';

/**
 * The runs a context-menu press on the Live section offers (HS2-D3JJ49): the run of the chip or row under the
 * pointer, otherwise every shown run the section names, each once. Empty when the section shows no run.
 */
export function liveCiMenuTargets(section: HTMLElement, pressed: EventTarget | null): CiClearTarget[] {
  const own = (pressed as Element | null)?.closest<HTMLElement>(RUN);
  const elements: HTMLElement[] =
    own && section.contains(own) ? [own] : Array.from(section.querySelectorAll<HTMLElement>(RUN));
  const seen = new Set<string>();
  return elements.flatMap((element) => {
    const target = ciClearTargetOf(element.dataset);
    if (!target) return [];
    const key = JSON.stringify([target.checkout, target.reportedAtMs, target.branch, target.workflow]);
    if (seen.has(key)) return [];
    seen.add(key);
    return [target];
  });
}

/**
 * Wire the project sidebar Live section's context menu (HS2-7PSBHQ, HS2-D3JJ49): a right-click on the section,
 * or the context-menu key or Shift+F10 on its focused toggle or CI chip (HS2-VWB4KK), opens **Clear CI Status** for the run under the pointer, or for
 * each shown run. The section's chips and rows carry each run's clear target. The menu follows the shared
 * context-menu dismissal. Production wires `document.body`; the UX demo wires its catalog root.
 */
export function wireLiveCiMenu(root: HTMLElement, { menu, clear }: LiveCiMenuBindings): () => void {
  const lifetime = createScope();
  // A key that opened the menu may also send a native contextmenu event; that event only suppresses the
  // browser menu (HS2-VWB4KK).
  let keyed = false;
  lifetime.add(
    delegate(root, 'keydown', SECTION, (event, target) => {
      const key = event as KeyboardEvent;
      if (!isContextMenuKey(key)) return;
      const element = target as HTMLElement,
        pressed = key.target as HTMLElement | null,
        focused = pressed && element.contains(pressed) ? pressed : element,
        targets = liveCiMenuTargets(element, focused);
      if (!targets.length) return;
      key.preventDefault();
      keyed = true;
      // HS2-VWB4KK: the keyboard menu anchors below the focused control in every engine, not where a key
      // event happens to report a position.
      const rect = focused.getBoundingClientRect();
      menu.value = {
        targets,
        ...viewportSafePointerPosition(rect.left, rect.bottom, window.innerWidth, window.innerHeight),
      };
    }),
  );
  // The opened menu takes focus, so the key comes back up outside the section.
  const release = () => {
    keyed = false;
  };
  root.addEventListener('keyup', release);
  lifetime.add(() => {
    root.removeEventListener('keyup', release);
  });
  // HS2-3AC8AS: a secondary press selected the chip's label behind this menu. WebKit starts that selection
  // with a `selectstart` after the press even when the press's default is prevented, so a press that will
  // open the menu cancels both, until the press ends or the menu opens.
  let menuPress = false;
  lifetime.add(
    delegate(root, 'mousedown', SECTION, (event, target) => {
      menuPress =
        isSecondaryPress(event as MouseEvent) && liveCiMenuTargets(target as HTMLElement, event.target).length > 0;
      if (menuPress) event.preventDefault();
    }),
  );
  // The selection starts on the pressed text node, which a selector delegate cannot match; the flag
  // already says the press was on this section.
  const cancelSelection = (event: Event) => {
    if (menuPress) event.preventDefault();
  };
  const pressEnded = () => {
    menuPress = false;
  };
  root.addEventListener('selectstart', cancelSelection);
  root.addEventListener('mouseup', pressEnded);
  lifetime.add(() => {
    root.removeEventListener('selectstart', cancelSelection);
    root.removeEventListener('mouseup', pressEnded);
  });
  lifetime.add(
    delegate(root, 'contextmenu', SECTION, (event, target) => {
      const element = target as HTMLElement,
        targets = liveCiMenuTargets(element, event.target);
      if (!targets.length) return;
      event.preventDefault();
      menuPress = false;
      if (keyed) {
        keyed = false;
        return;
      }
      const pointer = event as MouseEvent,
        // A key this section did not see reports no pointer: anchor below the focused control instead.
        keyboard = pointer.clientX === 0 && pointer.clientY === 0,
        focused = document.activeElement,
        rect = (keyboard && focused && element.contains(focused) ? focused : element).getBoundingClientRect();
      menu.value = {
        targets,
        // Kerf flips and shifts the menu at the point; the app estimates no menu size (HS2-52JZA3).
        ...viewportSafePointerPosition(
          keyboard ? rect.left : pointer.clientX,
          keyboard ? rect.bottom : pointer.clientY,
          window.innerWidth,
          window.innerHeight,
        ),
      };
    }),
  );
  lifetime.add(
    effect(() => {
      if (menu.value) revealContextPopupMenu('live-ci');
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.clearLiveCi.selector, (event, target) => {
      event.stopPropagation();
      const request = ciClearTargetOf((target as HTMLElement).dataset);
      menu.value = undefined;
      if (request) void clear(request);
    }),
  );
  lifetime.add(
    wireContextMenuDismissal(root, [
      {
        surface: 'live-ci',
        isOpen: () => Boolean(menu.value),
        stateToken: () => menu.value,
        close: () => {
          menu.value = undefined;
        },
        hide: true,
      },
    ]),
  );
  return () => {
    lifetime.dispose();
  };
}
