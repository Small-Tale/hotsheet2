import { openPopupMenuAt, type PopupMenuElement } from '@kerfjs/ui/popup-menu';
import { wireListReorder } from '@kerfjs/ui/wire-list-reorder';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneOrderMove } from '../api';
import { MILESTONE_SETTINGS_ACTIONS, milestoneOrderListId } from '../interaction-attrs/milestone-settings';

interface Bindings {
  projectKey: () => string | undefined;
  pin: (id: string, pinned: boolean) => void;
  move: (change: MilestoneOrderMove) => void;
  retry: () => void;
}

/** Scope every action to the project that rendered its row or menu. */
export function wireMilestoneSettings(root: HTMLElement, bindings: Bindings): () => void {
  const lifetime = createScope();
  const owns = (target: Element) => {
    const key = target.closest<HTMLElement>('[data-milestone-settings-project]')?.dataset.milestoneSettingsProject;
    return key !== undefined && key === bindings.projectKey();
  };
  lifetime.add(
    delegate(root, 'click', MILESTONE_SETTINGS_ACTIONS.pin.selector, (_event, target) => {
      if (!(target instanceof HTMLElement)) return;
      const { settingsMilestone, settingsPinned } = target.dataset;
      if (owns(target) && settingsMilestone) bindings.pin(settingsMilestone, settingsPinned !== 'true');
    }),
  );
  lifetime.add(
    delegate(root, 'click', MILESTONE_SETTINGS_ACTIONS.showOrder.selector, (_event, target) => {
      if (!(target instanceof HTMLElement) || !owns(target)) return;
      const menu = target.parentElement?.querySelector<PopupMenuElement>('[data-milestone-order-menu]');
      if (!menu) return;
      const { left, bottom } = target.getBoundingClientRect();
      openPopupMenuAt(menu, left, bottom, { opener: target, anchorTo: 'opener' });
    }),
  );
  // A secondary click opens the same row menu at the pointer, as list rows do (HS2-ZVFBV6).
  lifetime.add(
    delegate(root, 'contextmenu', MILESTONE_SETTINGS_ACTIONS.showOrder.selector, (event, target) => {
      if (!(target instanceof HTMLElement) || !owns(target) || !(event instanceof MouseEvent)) return;
      const menu = target.parentElement?.querySelector<PopupMenuElement>('[data-milestone-order-menu]');
      if (!menu) return;
      event.preventDefault();
      openPopupMenuAt(menu, event.clientX, event.clientY, { opener: target });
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
  let panel: HTMLElement | null = null;
  let disposeReorder: (() => void) | undefined;
  const armReorder = (_event: Event, row: Element) => {
    const next = row.closest<HTMLElement>('[data-milestone-settings-project]');
    if (!next || next === panel || !owns(row)) return;
    disposeReorder?.();
    panel = next;
    disposeReorder = wireListReorder(next, {
      onReorder({ listId, sourceIds, target }) {
        const key = bindings.projectKey();
        const milestoneId = sourceIds.at(0);
        if (key !== undefined && listId === milestoneOrderListId(key) && sourceIds.length === 1 && milestoneId) {
          bindings.move({ milestone_id: milestoneId, target_id: target.id, placement: target.position });
        }
      },
    });
  };
  // The pane is rendered on demand. Arm its own scope before the first event reaches the row.
  const reorderable = '[data-milestone-settings-project] [draggable="true"]';
  lifetime.add(delegateCapture(root, 'dragstart', reorderable, armReorder));
  lifetime.add(delegateCapture(root, 'keydown', reorderable, armReorder));
  lifetime.add(() => disposeReorder?.());
  return () => {
    lifetime.dispose();
  };
}
