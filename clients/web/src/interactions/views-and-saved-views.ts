import { delegate, delegateCapture, effect, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type FullTicket } from '../api';
import {
  type OrchestrationTimelineBindings,
  wireOrchestrationTimeline,
} from '../components/orchestration-timeline-interactions';
import { type SavedViewContextMenuState } from '../components/saved-view-context-menu';
import { menuTriggerAnchor, revealContextPopupMenu, viewportSafePointerPosition } from '../context-menu-position';
import { createCoalescedInput } from '../debounced-autosave';
import { TICKET_GROUP_ACTIONS, TICKET_GROUP_TARGETS } from '../interaction-attrs/ticket-groups';
import {
  VIEWS_AND_SAVED_VIEWS_ACTIONS,
  VIEWS_AND_SAVED_VIEWS_TARGETS,
} from '../interaction-attrs/views-and-saved-views';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import { type TicketView } from '../ticket-views';
import { data } from './dom';
import { type Control } from './types';

/** Live application bindings used by this handler group. */
export interface ViewAndSavedViewInteractionsDependencies {
  readonly selectedCorruptKey: Signal<string | undefined>;
  readonly selectedTicketKeys: Signal<string[]>;
  ticketSelectionAnchor: string | undefined;
  readonly selectedTicket: Signal<FullTicket | null>;
  readonly selectTicketView: (next: TicketView, { refresh }?: { refresh?: boolean }) => void;
  readonly isEditableEvent: (event: Event) => boolean;
  readonly openSavedViewDialog: () => void;
  readonly savedViewMenu: Signal<SavedViewContextMenuState | undefined>;
  readonly openSavedViewRename: (viewId: string) => void;
  readonly openSavedViewDelete: (viewId: string) => void;
  readonly savedViewName: Signal<string>;
  readonly savedViewError: Signal<string>;
  readonly saveSavedView: (form: HTMLFormElement) => Promise<void>;
  readonly closeSavedViewDialog: () => void;
  readonly savedViewBusy: Signal<boolean>;
  readonly deleteSavedView: () => Promise<void>;
  readonly closeSavedViewDelete: () => void;
  readonly savedViewDeleteBusy: Signal<boolean>;
  /** HS2-J89JC7: the Orchestration view's cards, groups, kick-off, and inspector actions. */
  readonly orchestrationView: OrchestrationTimelineBindings;
  readonly selectProviderQueueSource?: (connectionId: string) => void;
  readonly refreshProviderQueue?: () => void;
  /** HS2-CPBSG9: show or hide the Workers view's past workers. */
  readonly togglePastWorkers?: () => void;
  /** HS2-F27PB6: a worker card's scoped Git status dialog. */
  readonly workerGitStatus?: {
    readonly open: (worker: string) => void;
    readonly refresh: () => void;
    readonly close: () => void;
  };
  /** HS2-15VJSS: a Release Train block's Depart Now, for the worker pool its block names. */
  readonly departReleaseTrain?: (source: string) => void;
}

/** Register this group only when the application wiring owner invokes it. */
export function wireViewAndSavedViewInteractions(dependencies: ViewAndSavedViewInteractionsDependencies) {
  const lifetime = createScope();
  const {
    selectedCorruptKey,
    selectedTicketKeys,
    selectedTicket,
    selectTicketView,
    isEditableEvent,
    openSavedViewDialog,
    savedViewMenu,
    openSavedViewRename,
    openSavedViewDelete,
    savedViewName,
    savedViewError,
    saveSavedView,
    closeSavedViewDialog,
    savedViewBusy,
    deleteSavedView,
    closeSavedViewDelete,
    savedViewDeleteBusy,
    orchestrationView,
    selectProviderQueueSource,
    refreshProviderQueue,
    togglePastWorkers,
    workerGitStatus,
    departReleaseTrain,
  } = dependencies;
  lifetime.add(wireOrchestrationTimeline(document.body, orchestrationView));
  lifetime.add(
    delegate(document.body, 'change', VIEWS_AND_SAVED_VIEWS_TARGETS.providerQueueSource.selector, (_event, target) => {
      selectProviderQueueSource?.((target as HTMLElement & { value: string }).value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.refreshProviderQueue.selector, () => {
      refreshProviderQueue?.();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.togglePastWorkers.selector, () => {
      togglePastWorkers?.();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.departReleaseTrain.selector, (_event, target) => {
      const source = target.closest('[data-train-source]')?.getAttribute('data-train-source');
      if (source) departReleaseTrain?.(source);
    }),
  );
  // HS2-F27PB6: the dialog is removed with its state, so focus returns to the opening control here.
  let workerGitStatusOpener: HTMLElement | undefined;
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.openWorkerGitStatus.selector, (_event, target) => {
      const worker = target.closest('[data-worker-id]')?.getAttribute('data-worker-id');
      if (!worker) return;
      workerGitStatusOpener = target as HTMLElement;
      workerGitStatus?.open(worker);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.refreshWorkerGitStatus.selector, () => {
      workerGitStatus?.refresh();
    }),
  );
  // The close button and Escape ask to close; clear the state in the same turn (controlled-open).
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-worker-git-status]', () => {
      workerGitStatus?.close();
      const opener = workerGitStatusOpener;
      workerGitStatusOpener = undefined;
      queueMicrotask(() => {
        if (opener?.isConnected) opener.focus();
      });
    }),
  );
  const savedViewNameInput = createCoalescedInput<string>((name) => {
    savedViewName.value = name;
  });
  lifetime.add(() => {
    savedViewNameInput.cancel();
  });
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_TARGETS.ticketSelectionRoot.selector, (event) => {
      const pointer = event as MouseEvent;
      if (
        (event.target as Element).closest('[data-action="select-ticket-row"]') ||
        // Showing or hiding past workers keeps the selected ticket and its inspector (HS2-CPBSG9).
        (event.target as Element).closest(VIEWS_AND_SAVED_VIEWS_ACTIONS.togglePastWorkers.selector) ||
        // Opening a worker's Git status keeps the selection too (HS2-F27PB6).
        (event.target as Element).closest(VIEWS_AND_SAVED_VIEWS_ACTIONS.openWorkerGitStatus.selector) ||
        // Departing the release train keeps it as well (HS2-15VJSS).
        (event.target as Element).closest(VIEWS_AND_SAVED_VIEWS_ACTIONS.departReleaseTrain.selector) ||
        // Collapsing or expanding a group, or opening its menu, keeps the selection, so an expanded
        // group shows the members a column's Select All took while it was collapsed (HS2-3SJ5G8).
        // A click anywhere in a group's frame selects its members instead (HS2-3GHMPB).
        (event.target as Element).closest(
          `${TICKET_GROUP_ACTIONS.toggleTicketGroup.selector}, ${TICKET_GROUP_ACTIONS.openTicketGroupMenu.selector}, ${TICKET_GROUP_TARGETS.group.selector}`,
        ) ||
        pointer.shiftKey ||
        pointer.metaKey ||
        pointer.ctrlKey
      )
        return;
      selectedCorruptKey.value = undefined;
      selectedTicketKeys.value = [];
      dependencies.ticketSelectionAnchor = undefined;
      selectedTicket.value = null;
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.selectView.selector, (_event, target) => {
      selectTicketView((data(target).itemId ?? 'all') as TicketView);
    }),
  );
  lifetime.add(
    delegateCapture(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.addView.selector, (event) => {
      if (isEditableEvent(event)) return;
      openSavedViewDialog();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.openSavedViewMenu.selector, (event, target) => {
      event.stopPropagation();
      const id = data(target).itemId,
        label = data(target).itemLabel;
      if (!id || !label) return;
      savedViewMenu.value = { id, label, ...menuTriggerAnchor(target as HTMLElement) };
    }),
  );
  effect(() => {
    // Partial dependencies in the handler-transition tests may omit this signal.
    const state = (savedViewMenu as typeof savedViewMenu | undefined)?.value;
    if (state) revealContextPopupMenu('saved-view', state);
  });
  lifetime.add(
    delegate(document.body, 'contextmenu', '[data-saved-view-id]', (event, target) => {
      event.preventDefault();
      const row = target.closest<HTMLElement>('.view-navigation__item') ?? (target as HTMLElement),
        id = data(row).savedViewId,
        label = data(row).savedViewLabel,
        pointer = event as MouseEvent;
      if (!id || !label) return;
      savedViewMenu.value = {
        id,
        label,
        ...viewportSafePointerPosition(pointer.clientX, pointer.clientY, window.innerWidth, window.innerHeight),
      };
    }),
  );
  // HS2-PR3HXJ: Shift+F10 or the context-menu key on a saved view's focused row opens the same menu below
  // it; WebKit sends no keyboard `contextmenu`. The row's More Actions button stays the visible route.
  // HS2-QN9PAV: anchored to the row's box at its leading edge; the row starts inside Kerf's viewport padding,
  // which Kerf now absorbs with a shift instead of flipping to the trailing edge (KF-449TPE, HS2-7JYX6T).
  lifetime.add(
    wireKeyboardContextMenu(document.body, '[data-saved-view-id]', (target, keyboard) => {
      const row = target.closest<HTMLElement>('.view-navigation__item') ?? target,
        id = data(row).savedViewId,
        label = data(row).savedViewLabel;
      if (!id || !label) return false;
      savedViewMenu.value = { id, label, ...keyboardMenuTrigger(target, keyboard) };
      return true;
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.editSavedView.selector, (event, target) => {
      event.stopPropagation();
      savedViewMenu.value = undefined;
      openSavedViewRename(data(target).itemId!);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.deleteSavedView.selector, (event, target) => {
      event.stopPropagation();
      savedViewMenu.value = undefined;
      openSavedViewDelete(data(target).itemId!);
    }),
  );
  lifetime.add(
    delegate(document.body, 'input', VIEWS_AND_SAVED_VIEWS_TARGETS.savedViewNameField.selector, (_event, target) => {
      // A stale error clears at once; the name itself publishes per typing pause (HS2-9CWDSB).
      if (savedViewError.value) savedViewError.value = '';
      savedViewNameInput.schedule((target as Control).value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'focusout', VIEWS_AND_SAVED_VIEWS_TARGETS.savedViewNameField.selector, () => {
      savedViewNameInput.flush();
    }),
  );
  lifetime.add(
    delegate(document.body, 'submit', VIEWS_AND_SAVED_VIEWS_ACTIONS.saveSavedView.selector, (event, target) => {
      event.preventDefault();
      savedViewNameInput.flush();
      void saveSavedView(target as HTMLFormElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.cancelSavedView.selector, () => {
      savedViewNameInput.cancel();
      closeSavedViewDialog();
    }),
  );
  lifetime.add(
    delegate(document.body, 'kui-request-close', VIEWS_AND_SAVED_VIEWS_TARGETS.savedViewDialog.selector, (event) => {
      if (savedViewBusy.value) {
        event.preventDefault();
        return;
      }
      savedViewNameInput.cancel();
      closeSavedViewDialog();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.confirmDeleteSavedView.selector, () => {
      void deleteSavedView();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.cancelDeleteSavedView.selector, () => {
      closeSavedViewDelete();
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'kui-request-close',
      VIEWS_AND_SAVED_VIEWS_TARGETS.savedViewDeleteDialog.selector,
      (event) => {
        if (savedViewDeleteBusy.value) {
          event.preventDefault();
          return;
        }
        closeSavedViewDelete();
      },
    ),
  );
  return () => {
    lifetime.dispose();
  };
}
