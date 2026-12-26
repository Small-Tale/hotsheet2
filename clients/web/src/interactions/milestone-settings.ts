import { openPopupMenuAt, type PopupMenuElement } from '@kerfjs/ui/popup-menu';
import { isContentItemActivation } from '@kerfjs/ui/wire-content-items';
import { wireListReorder } from '@kerfjs/ui/wire-list-reorder';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneOrderMove } from '../api';
import { openContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { milestoneOrderMoves } from '../features/milestone-settings';
import { WORK_FOCUS_FIELD } from '../features/milestone-work-focus';
import { MILESTONE_SETTINGS_ACTIONS } from '../interaction-attrs/milestone-settings';
import { wireKeyboardContextMenu } from '../keyboard-context-menu';

interface Bindings {
  projectKey: () => string | undefined;
  pin: (id: string, pinned: boolean) => void;
  move: (change: MilestoneOrderMove) => void;
  retry: () => void;
  workFocus?: {
    edit: (ids: readonly string[]) => void;
    apply: () => void;
    discard: () => void;
    repair: () => void;
    retry: () => void;
  };
  /** Show this card's milestone in the right sidebar's inspector (HS2-0QGM8S). */
  select?: (id: string) => void;
  /** Open the Edit Milestone dialog for this card (HS2-FVA59D). */
  edit?: (id: string) => void;
}

const CARD = '[data-settings-card-id]';

/** The settings page Milestones' cards are on, as the workspace toolbar's "…" names it (HS2-S0AC2V). */
export const MILESTONE_SETTINGS_PAGE = 'milestones';

/** A rendered card's context menu in the Milestones settings panel of `projectKey`. */
function cardMenuOf(root: ParentNode, projectKey: string | undefined, id: string): PopupMenuElement | undefined {
  const panel = [...root.querySelectorAll<HTMLElement>('[data-milestone-settings-project]')].find(
    (item) => item.dataset.milestoneSettingsProject === projectKey,
  );
  return [...(panel?.querySelectorAll<PopupMenuElement>('[data-milestone-order-menu]') ?? [])].find(
    (item) => item.dataset.milestoneOrderMenu === id,
  );
}

/**
 * HS2-S0AC2V: open milestone `id`'s card menu where another control asked for it, such as below the
 * workspace toolbar's "…" (`at` from `menuTriggerAnchor`). The menu is the card's own, so its entries
 * and actions are the same as from a right-click. Returns whether a menu opened.
 */
export function openMilestoneCardMenu(
  root: ParentNode,
  projectKey: string | undefined,
  id: string,
  at: TriggeredMenuState,
): boolean {
  const menu = cardMenuOf(root, projectKey, id);
  if (!menu) return false;
  openContextPopupMenu(menu, at);
  return true;
}

/** Scope every action to the project that rendered its card or menu. */
export function wireMilestoneSettings(root: HTMLElement, bindings: Bindings): () => void {
  const lifetime = createScope();
  const owns = (target: Element) => {
    const key = target.closest<HTMLElement>('[data-milestone-settings-project]')?.dataset.milestoneSettingsProject;
    return key !== undefined && key === bindings.projectKey();
  };
  const cardId = (target: Element) => target.closest<HTMLElement>(CARD)?.dataset.settingsCardId;
  lifetime.add(
    delegate(root, 'click', MILESTONE_SETTINGS_ACTIONS.pin.selector, (_event, target) => {
      if (!(target instanceof HTMLElement)) return;
      const { settingsMilestone, settingsPinned } = target.dataset;
      if (owns(target) && settingsMilestone) bindings.pin(settingsMilestone, settingsPinned !== 'true');
    }),
  );
  // The card's own activation, by pointer, Enter, or Space; its nested pin toggle does not select it.
  lifetime.add(
    delegate(root, 'click', MILESTONE_SETTINGS_ACTIONS.select.selector, (event, target) => {
      if (!(target instanceof HTMLElement) || !owns(target) || !isContentItemActivation(event, target)) return;
      const id = cardId(target);
      if (id) bindings.select?.(id);
    }),
  );
  // Double-click edits; the menu's Edit… is the keyboard path, since Enter selects the card (HS2-FVA59D).
  lifetime.add(
    delegate(root, 'dblclick', CARD, (event, target) => {
      if (!(target instanceof HTMLElement) || !owns(target) || !isContentItemActivation(event, target)) return;
      const id = cardId(target);
      if (id) bindings.edit?.(id);
    }),
  );
  // A secondary click opens the card's menu at the pointer; Shift+F10 or the context-menu key opens it at
  // the focused card (HS2-G39B4Y).
  const openMenu = (card: HTMLElement, point?: { x: number; y: number }) => {
    const id = cardId(card),
      panel = card.closest<HTMLElement>('[data-milestone-settings-project]'),
      menu =
        id && panel
          ? [...panel.querySelectorAll<PopupMenuElement>('[data-milestone-order-menu]')].find(
              (item) => item.dataset.milestoneOrderMenu === id,
            )
          : undefined;
    if (!menu) return false;
    const box = card.getBoundingClientRect();
    openPopupMenuAt(menu, point?.x ?? box.left + 16, point?.y ?? box.top + Math.min(box.height, 32), {
      opener: card,
    });
    return true;
  };
  lifetime.add(
    delegate(root, 'contextmenu', CARD, (event, target) => {
      if (!(target instanceof HTMLElement) || !owns(target) || !(event instanceof MouseEvent)) return;
      const card = target.closest<HTMLElement>(CARD)!,
        keyboard = event.clientX === 0 && event.clientY === 0;
      if (openMenu(card, keyboard ? undefined : { x: event.clientX, y: event.clientY })) event.preventDefault();
    }),
  );
  // HS2-XT3BA1: the key path goes through the shared helper, whose echo guard keeps Chromium's keyboard
  // `contextmenu` from reaching the pointer handler above.
  lifetime.add(
    wireKeyboardContextMenu(root, CARD, (card, event) => {
      if (!owns(card) || event.target !== card) return false;
      return openMenu(card);
    }),
  );
  lifetime.add(
    delegate(root, 'click', MILESTONE_SETTINGS_ACTIONS.move.selector, (_event, target) => {
      if (!(target instanceof HTMLElement)) return;
      const { settingsMilestone, milestoneOrderTarget, milestoneOrderPlacement } = target.dataset;
      if (
        owns(target) &&
        settingsMilestone &&
        milestoneOrderTarget &&
        (milestoneOrderPlacement === 'before' || milestoneOrderPlacement === 'after')
      ) {
        bindings.move({
          milestone_id: settingsMilestone,
          target_id: milestoneOrderTarget,
          placement: milestoneOrderPlacement,
        });
      }
    }),
  );
  lifetime.add(
    delegate(root, 'click', MILESTONE_SETTINGS_ACTIONS.retry.selector, (_event, target) => {
      if (owns(target)) bindings.retry();
    }),
  );
  if (bindings.workFocus) {
    lifetime.add(
      delegate(root, 'change', `kui-select[name="${WORK_FOCUS_FIELD}"]`, (_event, target) => {
        if (!owns(target)) return;
        const value = (target as HTMLElement & { value?: unknown }).value;
        if (Array.isArray(value) && value.every((id): id is string => typeof id === 'string'))
          bindings.workFocus?.edit(value);
      }),
    );
    const actions = [
      [MILESTONE_SETTINGS_ACTIONS.focusApply.selector, bindings.workFocus.apply],
      [MILESTONE_SETTINGS_ACTIONS.focusDiscard.selector, bindings.workFocus.discard],
      [MILESTONE_SETTINGS_ACTIONS.focusRepair.selector, bindings.workFocus.repair],
      [MILESTONE_SETTINGS_ACTIONS.focusRetry.selector, bindings.workFocus.retry],
    ] as const;
    for (const [selector, action] of actions)
      lifetime.add(
        delegate(root, 'click', selector, (_event, target) => {
          if (owns(target)) action();
        }),
      );
  }
  // Cards reorder by drag and Alt+Shift+Arrow through Kerf's wireListReorder, armed on the panel by the
  // first drag or key so the on-demand settings pane needs no render hook (HS2-V89JFR). Each list
  // reorders its own cards; the moves edit the shared order.
  let armed: HTMLElement | null = null;
  let disposeReorder: (() => void) | undefined;
  const arm = (_event: Event, card: Element) => {
    const panel = card.closest<HTMLElement>('[data-milestone-settings-project]');
    if (!panel || panel === armed || !owns(panel)) return;
    disposeReorder?.();
    armed = panel;
    disposeReorder = wireListReorder(panel, {
      onReorder({ sourceIds, target }) {
        if (!panel.isConnected || !owns(panel)) return;
        for (const move of milestoneOrderMoves(sourceIds, target)) bindings.move(move);
      },
    });
  };
  const reorderable = `${CARD}[draggable="true"]`;
  lifetime.add(delegateCapture(root, 'dragstart', reorderable, arm));
  lifetime.add(delegateCapture(root, 'keydown', reorderable, arm));
  lifetime.add(() => disposeReorder?.());
  return () => {
    lifetime.dispose();
  };
}
