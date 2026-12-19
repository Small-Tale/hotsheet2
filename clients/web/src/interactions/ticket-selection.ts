import { delegate, delegateCapture, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type FullTicket, type TicketCloseReason, type TicketRow as WireTicketRow } from '../api';
import { type BulkTicketDialogState } from '../components/bulk-ticket-dialog';
import { wireBulkTicketDialog } from '../components/bulk-ticket-dialog-interactions';
import { PENDING_ATTACHMENT_PICKER } from '../components/pending-attachment-picker';
import { type TicketCloseDialogState } from '../components/ticket-close-dialog';
import {
  collectionSelectAll,
  groupMemberKeys,
  ticketRowElement,
  ticketRowKey,
  wireTicketCollection,
} from '../components/ticket-collection-interactions';
import { wireTicketGroups } from '../components/ticket-group-interactions';
import {
  AUTOMATIC_TICKET_GROUP_CHOICE,
  NEW_TICKET_GROUP_CHOICE,
  REMOVE_FROM_GROUP_CONTEXT_ACTION,
  REOPEN_SELECTED_TICKETS_CONTEXT_ACTION,
  SET_MILESTONE_CONTEXT_ACTION,
} from '../components/ticket-row-context-menu';
import {
  isPlainTicketReselection,
  selectAllTickets,
  type TicketSelectionIntent,
  updateGroupSelection,
} from '../components/ticket-selection';
import { type MenuTrigger, menuTriggerAnchor } from '../context-menu-position';
import { copyText } from '../copy-text';
import { createCoalescedInput } from '../debounced-autosave';
import { draftFiles } from '../draft-file-recovery';
import { coalescedDraft } from '../draft-input-coalescing';
import type { TicketGroupsController } from '../features/ticket-groups';
import { routeFilePicker } from '../file-picker-routes';
import { insideMilestoneSignals } from '../interaction-attrs/milestones';
import { TICKET_GROUP_TARGETS } from '../interaction-attrs/ticket-groups';
import { TICKET_SELECTION_ACTIONS, TICKET_SELECTION_TARGETS } from '../interaction-attrs/ticket-selection';
import { errorText } from '../json-value';
import { matchesShortcut, type ShortcutChord } from '../keyboard-shortcuts';
import { shouldAutoOpenInspectorOnTap } from '../mobile-layout';
import { type BulkTicketAction } from '../ticket-bulk-operations';
import { duplicateTargetKey } from '../ticket-close';
import type { TicketRowFocusContinuity } from '../ticket-row-focus';
import type { StoredPendingAttachment } from '../workspace-session';
import { data } from './dom';
import { type Control, type NotWorkingTarget, type PendingEvidence } from './types';

/** Live application bindings used by this handler group. */
export interface TicketSelectionInteractionsDependencies {
  readonly viewportMobile: Signal<boolean>;
  /** Open the inspector overlay on a phone (Kerf closes the sidebar); a no-op on larger layouts. */
  /** A phone pushes the tapped ticket's reader, resetting the stack to the list plus it (HS2-AZTESX). */
  readonly revealInspectorOverlay: (trigger?: HTMLElement) => boolean;
  /** Select by selection key: the ticket's source-qualified id (HS2-0SB96H). */
  readonly selectTickets: (
    key: string,
    intent?: { range?: boolean; toggle?: boolean },
    ordered?: string[],
  ) => Promise<FullTicket | null> | Promise<(FullTicket & { store: string }) | undefined>;
  readonly selectionOrder: (target: Element) => string[];
  /** The order a Shift range runs over, collapsed groups' members included (HS2-XX6HHA). */
  readonly rangeOrder: (target: Element) => string[];
  readonly selectedTicketKeys: Signal<string[]>;
  readonly terminalRailScreen: Signal<'root' | 'ticket'>;
  readonly selectedTicket: Signal<FullTicket | null>;
  readonly visibleTickets: () => WireTicketRow[];
  readonly cancelTicketDrafts: () => void;
  readonly selectedCorruptKey: Signal<string | undefined>;
  ticketSelectionAnchor: string | undefined;
  readonly openTicketReader: (key: string, ordered?: string[], trigger?: HTMLElement) => Promise<void>;
  readonly ticketContextMenu: Signal<
    | {
        x: number;
        y: number;
        trigger?: MenuTrigger;
        ticketKey: string;
        hideUpNext?: boolean;
        group?: string;
        groupScope?: string;
        qualifiedId?: string;
      }
    | undefined
  >;
  readonly selectedRows: () => WireTicketRow[];
  readonly openBulkMilestone: (keys: string[]) => void;
  readonly executeBulkTicketAction: (action: BulkTicketAction, targetKeys?: string[]) => Promise<boolean>;
  readonly tickets: Signal<WireTicketRow[]>;
  /** HS2-9WXBGF: loaded rows beyond the list (the inspected milestone's members) a menu may act on. */
  readonly contextTicketRows?: () => WireTicketRow[];
  readonly openNotWorking: (ticket: WireTicketRow, mode?: NotWorkingTarget['mode']) => void;
  readonly openTicketClose: (ticket: WireTicketRow) => void;
  readonly copySelection: (cut: boolean) => void;
  readonly pasteSelection: () => Promise<void>;
  readonly showToast: (message: string) => void;
  readonly openBulkTicketDialog: (kind: 'add-tag' | 'remove-tag' | 'delete', targetKeys?: string[]) => void;
  readonly restoreTrashedTickets: (targetKeys: readonly string[]) => Promise<void>;
  bulkTicketKeys: string[];
  readonly bulkTicketDialog: Signal<BulkTicketDialogState | undefined>;
  readonly openEmptyTrash: () => void;
  readonly emptyTrash: () => Promise<void>;
  readonly setTicketCloseReason: (reason: TicketCloseReason) => void;
  readonly searchTicketCloseTargets: (query: string) => void;
  readonly ticketCloseDialog: Signal<TicketCloseDialogState | undefined>;
  readonly submitTicketClose: () => Promise<void>;
  readonly closeTicketCloseDialog: () => void;
  ticketLinkReturnFocus: HTMLElement | undefined;
  readonly openDuplicateTarget: (id: string, opener?: Element) => Promise<void>;
  readonly openFollowUpComposer: (ticket: WireTicketRow) => void;
  readonly notWorkingNote: Signal<string>;
  readonly scheduleProjectSessionPersistence: () => void;
  readonly presentNotWorkingDialog: () => void;
  readonly addNotWorkingFiles: (files: FileList | File[]) => Promise<void>;
  readonly draftScope: (kind: 'composer' | 'not-working', projectId?: string) => string;
  readonly notWorkingTarget: Signal<NotWorkingTarget>;
  readonly notWorkingFiles: Signal<PendingEvidence[]>;
  readonly notWorkingUnrestoredFiles: Signal<StoredPendingAttachment[]>;
  readonly submitNotWorking: () => Promise<void>;
  readonly closeNotWorking: (clearStored?: boolean) => void;
  readonly notWorkingSubmitting: Signal<boolean>;
  readonly keyboardShortcutOverrides: Signal<Record<string, ShortcutChord>>;
  /** Ticket group membership, collapse, rename, and ungroup (HS2-3XNTSD). */
  readonly ticketGroups: TicketGroupsController;
  /** Add to Group › Automatic: ask the default AI tool to choose or name a group (HS2-4C32A0). */
  readonly runAutomaticTicketGroup: (keys: string[]) => void;
  readonly appleShortcutPlatform: boolean;
  /** Keeps focus on a ticket row whose node a render or dialog replaced (HS2-Z974RD). */
  readonly ticketRowFocus: TicketRowFocusContinuity;
}

/** Register this group only when the application wiring owner invokes it. */
export function wireTicketSelectionInteractions(dependencies: TicketSelectionInteractionsDependencies) {
  const lifetime = createScope();
  const {
    viewportMobile,
    revealInspectorOverlay,
    selectTickets,
    selectionOrder,
    rangeOrder,
    selectedTicketKeys,
    terminalRailScreen,
    selectedTicket,
    visibleTickets,
    cancelTicketDrafts,
    selectedCorruptKey,
    openTicketReader,
    ticketContextMenu,
    selectedRows,
    executeBulkTicketAction,
    openBulkMilestone,
    tickets,
    contextTicketRows,
    openNotWorking,
    openTicketClose,
    copySelection,
    pasteSelection,
    showToast,
    openBulkTicketDialog,
    restoreTrashedTickets,
    bulkTicketDialog,
    openEmptyTrash,
    emptyTrash,
    setTicketCloseReason,
    searchTicketCloseTargets,
    ticketCloseDialog,
    submitTicketClose,
    closeTicketCloseDialog,
    openDuplicateTarget,
    openFollowUpComposer,
    notWorkingNote,
    scheduleProjectSessionPersistence,
    presentNotWorkingDialog,
    addNotWorkingFiles,
    draftScope,
    notWorkingTarget,
    notWorkingFiles,
    notWorkingUnrestoredFiles,
    submitNotWorking,
    closeNotWorking,
    notWorkingSubmitting,
    keyboardShortcutOverrides,
    appleShortcutPlatform,
    ticketGroups,
    runAutomaticTicketGroup,
  } = dependencies;
  const closeTargetSearchInput = createCoalescedInput<string>((query) => {
      searchTicketCloseTargets(query);
    }),
    // A registered draft, so the session save, page hide and project switch publish a note still
    // waiting for its pause (HS2-VX4PW6).
    notWorkingNoteInput = coalescedDraft<string>((note) => {
      notWorkingNote.value = note;
      scheduleProjectSessionPersistence();
      presentNotWorkingDialog();
    });
  lifetime.add(() => {
    closeTargetSearchInput.cancel();
    notWorkingNoteInput.cancel();
  });
  /** The row a menu target key names, never a sibling source's same-slug ticket (HS2-0SB96H). */
  const menuTicket = (key: string) =>
    tickets.value.find((item) => item.qualified_id === key) ??
    contextTicketRows?.().find((item) => item.qualified_id === key);
  /**
   * Select a set of tickets at once, as a column header's Select All does. A hidden inspector stays
   * hidden: it opens on its own only to show one ticket's details, never a multi-selection (HS2-85TR7P).
   */
  function selectMany(keys: string[], anchor = keys[0]): void {
    cancelTicketDrafts();
    selectedCorruptKey.value = undefined;
    selectedTicketKeys.value = keys;
    dependencies.ticketSelectionAnchor = anchor;
    selectedTicket.value = null;
  }
  /**
   * Select a group's members in one container (the list, or one board column) from its frame or its
   * menu's Select All in Group (HS2-EYEGDQ, HS2-3GHMPB). A collapsed group stays collapsed: its members
   * come from the keys it carries, as a column Select All reads them (HS2-3SJ5G8). Drawn rows keep the
   * active sort's order.
   */
  function selectGroupMembers(frame: HTMLElement, intent: TicketSelectionIntent = {}): void {
    const members = groupMemberKeys(frame);
    if (members.length === 0) return;
    const next = updateGroupSelection(
        rangeOrder(frame),
        { anchor: dependencies.ticketSelectionAnchor, selected: new Set(selectedTicketKeys.value) },
        members,
        intent,
      ),
      selected = [...next.selected];
    // One ticket is an ordinary single selection, so the inspector shows it.
    const [only] = selected;
    if (selected.length === 1 && only) {
      void selectTickets(only, undefined, [only]);
      return;
    }
    selectMany(selected, next.anchor);
  }
  function groupFrame(group: string, scope: string): HTMLElement | undefined {
    return [...document.querySelectorAll<HTMLElement>(TICKET_GROUP_TARGETS.group.selector)].find(
      (element) => element.dataset.ticketGroup === group && element.dataset.ticketGroupScope === scope,
    );
  }
  function selectGroup(group: string, scope: string): void {
    const frame = groupFrame(group, scope);
    if (frame) selectGroupMembers(frame);
  }
  lifetime.add(dependencies.ticketRowFocus.wire(document.body));
  lifetime.add(
    wireTicketCollection(document.body, {
      selectedKeys: () => selectedTicketKeys.value,
      selectionOrder,
      rangeOrder,
      select: (key, intent, ordered, row, event) => {
        const pointer = event.type === 'click' ? (event as MouseEvent) : undefined,
          rail = Boolean(pointer && row.closest('[data-component="terminal-ticket-rail-list"]'));
        // Mobile has no side inspector, so a plain tap on a workspace-list ticket pushes its reader onto
        // the phone navigation stack, and Back returns to the list (HS2-N7RPFP, HS2-AZTESX). Range/toggle
        // multi-select taps and the terminal rail never push.
        if (
          pointer &&
          shouldAutoOpenInspectorOnTap({
            mobile: viewportMobile.value,
            rail,
            shiftKey: pointer.shiftKey,
            metaKey: pointer.metaKey,
            ctrlKey: pointer.ctrlKey,
          })
        )
          revealInspectorOverlay(row);
        // A Workers card is always a single selection; list and board rows keep range and toggle.
        const workers = Boolean(row.closest('[data-worker-view]')),
          loading = workers ? selectTickets(key, {}, [key]) : selectTickets(key, intent, ordered),
          single = selectedTicketKeys.value.length === 1 ? selectedTicketKeys.value[0] : undefined;
        // The rail pushes the detail at once; an uncached ticket shows its row-backed partial while
        // the full detail loads (HS2-1ABEYX). A failed read pops back to the list.
        if (rail && single) terminalRailScreen.value = 'ticket';
        void loading.then((ticket) => {
          const stillSingle = single && selectedTicketKeys.value.length === 1 && selectedTicketKeys.value[0] === single;
          if (rail && !ticket && stillSingle) terminalRailScreen.value = 'root';
        });
      },
      isSelectAll: (keyboard) =>
        matchesShortcut('select-all-tickets', keyboard, keyboardShortcutOverrides.value, appleShortcutPlatform),
      // ⌘A selects every ticket, including the members of collapsed groups (HS2-3SJ5G8); the
      // anchor stays on a drawn row so a later range starts from a visible ticket.
      selectAll: (row) => {
        const board = row.closest('[data-component="ticket-board"]'),
          { keys, reachable } = board
            ? collectionSelectAll(board)
            : {
                keys: visibleTickets().map((ticket) => ticket.qualified_id),
                reachable: ticketGroups.navigable(visibleTickets()).map((ticket) => ticket.qualified_id),
              },
          next = selectAllTickets(keys, reachable);
        dependencies.ticketSelectionAnchor = next.anchor;
        selectedTicketKeys.value = [...next.selected];
      },
      selectColumn: (keys, reachable) => {
        selectMany(keys, selectAllTickets(keys, reachable).anchor);
      },
      openReader: (key, ordered, row) => {
        void openTicketReader(key, ordered, row);
      },
      contextMenu: () => ticketContextMenu.value,
      setContextMenu: (menu) => {
        ticketContextMenu.value = menu;
      },
      onContextField: (field, value, keys) => {
        void executeBulkTicketAction({ kind: 'field', field, value }, keys);
      },
      onContextGroup: (group, keys) => {
        if (group === NEW_TICKET_GROUP_CHOICE) ticketGroups.openNewGroup(keys);
        else if (group === AUTOMATIC_TICKET_GROUP_CHOICE) runAutomaticTicketGroup(keys);
        else void ticketGroups.setGroup(keys, group);
      },
      onContextAction: (action, keys, menuKey) => {
        const selected = keys.flatMap((key) => menuTicket(key) ?? []);
        if (action === SET_MILESTONE_CONTEXT_ACTION.action) {
          openBulkMilestone(keys);
          return;
        }
        if (action === REMOVE_FROM_GROUP_CONTEXT_ACTION.action) {
          void ticketGroups.setGroup(keys, null);
          return;
        }
        if (action === REOPEN_SELECTED_TICKETS_CONTEXT_ACTION.action) {
          void executeBulkTicketAction({ kind: 'reopen' }, keys);
          return;
        }
        if (action === 'Report not working' || action === 'Reopen ticket' || action === 'Close ticket') {
          // These act on the ticket the menu was opened on, not the whole selection.
          const ticket = menuTicket(menuKey);
          if (!ticket) return;
          if (action === 'Close ticket') openTicketClose(ticket);
          else openNotWorking(ticket, action === 'Reopen ticket' ? 'reopen' : undefined);
          return;
        }
        if (action === 'Open ticket') {
          const row = ticketRowElement(document, menuKey);
          // HS2-9WXBGF: a milestone inspector card opens its ticket through its own activation, which
          // reads the ticket by source whether or not the list has loaded it (HS2-Q4BW16).
          if (row && insideMilestoneSignals(row)) {
            row.click();
            return;
          }
          void openTicketReader(menuKey, undefined, row ?? undefined);
          return;
        }
        if (action === 'Copy ticket IDs') {
          // The copied IDs are the slugs people read; the targets are still chosen by key (HS2-0SB96H).
          const slugs = selected.map((ticket) => ticket.slug);
          // Copy before the click gesture ends so Safari's synchronous fallback can run.
          void copyText(slugs.join('\n'))
            .then(() => {
              showToast(slugs.length === 1 ? `${slugs[0]} copied to clipboard.` : `${slugs.length} ticket IDs copied.`);
            })
            .catch((reason: unknown) => {
              showToast(`Copy failed: ${errorText(reason)}`);
            });
          return;
        }
        if (action === 'Verify ticket') {
          void executeBulkTicketAction({ kind: 'field', field: 'status', value: 'verified' }, keys);
          return;
        }
        if (action === 'Toggle Up Next' && selected.length) {
          void executeBulkTicketAction({ kind: 'up-next', value: !selected.every((ticket) => ticket.up_next) }, keys);
          return;
        }
        if (action === 'Duplicate ticket') {
          copySelection(false);
          void pasteSelection();
          return;
        }
        if (action === 'Create follow-up') {
          const ticket = menuTicket(menuKey);
          if (ticket) openFollowUpComposer(ticket);
          return;
        }
        if (action === 'Move to Backlog') {
          void executeBulkTicketAction({ kind: 'field', field: 'status', value: 'backlog' }, keys);
          return;
        }
        if (action === 'Archive ticket') {
          void executeBulkTicketAction({ kind: 'field', field: 'status', value: 'archive' }, keys);
          return;
        }
        if (action === 'Add tag' || action === 'Remove tag' || action === 'Delete ticket') {
          openBulkTicketDialog(
            action === 'Add tag' ? 'add-tag' : action === 'Remove tag' ? 'remove-tag' : 'delete',
            keys,
          );
          return;
        }
        if (action === 'Restore ticket') void restoreTrashedTickets(keys);
      },
    }),
  );
  lifetime.add(
    delegateCapture(
      document.body,
      'pointerdown',
      TICKET_SELECTION_ACTIONS.selectTicketRow.selector,
      (event, target) => {
        const pointer = event as PointerEvent,
          active = document.activeElement,
          key = ticketRowKey(target);
        if (
          pointer.button === 0 &&
          active instanceof HTMLElement &&
          active.closest(
            '[data-component="ticket-inspector-header"], [data-component="ticket-inspector-body"], [data-component="ticket-reader"], [data-reader-part="header"]',
          ) &&
          active.matches(
            'input, textarea, select, kui-select, [role="textbox"], [contenteditable]:not([contenteditable="false"])',
          ) &&
          isPlainTicketReselection(selectedTicketKeys.value, selectedTicket.value?.qualified_id, key, {
            range: pointer.shiftKey,
            toggle: pointer.metaKey || pointer.ctrlKey,
          })
        )
          event.preventDefault();
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.toggleSelectedUpNext.selector, () => {
      const selected = selectedRows();
      if (selected.length === 0) return;
      void executeBulkTicketAction(
        { kind: 'up-next', value: !selected.every((ticket) => ticket.up_next) },
        selected.map((ticket) => ticket.qualified_id),
      );
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.openSelectedTicketActions.selector, (_event, target) => {
      const [first] = selectedRows();
      if (!first) return;
      // The menu anchors to the button, trailing edges aligned, below it when it fits (HS2-52JZA3).
      ticketContextMenu.value = {
        ...menuTriggerAnchor(target as HTMLElement),
        ticketKey: first.qualified_id,
        hideUpNext: true,
      };
    }),
  );
  lifetime.add(
    wireTicketGroups(document.body, {
      toggle: (group) => {
        ticketGroups.toggleGroup(group);
      },
      openMenu: (group, x, y, scope, trigger) => {
        ticketContextMenu.value = { x, y, trigger, ticketKey: '', group, groupScope: scope };
      },
      selectAll: (group, scope) => {
        ticketContextMenu.value = undefined;
        selectGroup(group, scope);
      },
      selectFrame: (_group, _scope, frame, intent) => {
        selectGroupMembers(frame, intent);
      },
      // HS2-4AYKJK: the keyboard twin of dragging a board group to another column. The members this
      // column holds, collapsed ones included, move in one undoable batch, and stay grouped.
      moveTo: (group, scope, status) => {
        ticketContextMenu.value = undefined;
        const frame = groupFrame(group, scope);
        if (!frame) return;
        const members = new Set(groupMemberKeys(frame)),
          eligible = tickets.value
            .filter((ticket) => members.has(ticket.qualified_id) && ticket.status !== status)
            .map((ticket) => ticket.qualified_id);
        if (eligible.length) void executeBulkTicketAction({ kind: 'field', field: 'status', value: status }, eligible);
      },
      rename: (group) => {
        ticketContextMenu.value = undefined;
        ticketGroups.openRenameGroup(group);
      },
      ungroup: (group) => {
        ticketContextMenu.value = undefined;
        void ticketGroups.ungroup(group);
      },
      merge: (group) => {
        ticketContextMenu.value = undefined;
        void ticketGroups.mergeDuplicates(group);
      },
      editName: (name) => {
        ticketGroups.editDialogName(name);
      },
      nameChangesValidity: (name) => ticketGroups.nameChangesValidity(name),
      submitName: (name) => {
        void ticketGroups.submitDialog(name);
      },
      dismissDialog: () => {
        ticketGroups.closeDialog();
      },
    }),
  );
  lifetime.add(
    wireBulkTicketDialog(document.body, {
      submitTag: (mode, tag) => {
        void executeBulkTicketAction(
          { kind: mode === 'add' ? 'add-tag' : 'remove-tag', tag },
          dependencies.bulkTicketKeys,
        );
      },
      confirmDelete: () => {
        void executeBulkTicketAction({ kind: 'delete' }, dependencies.bulkTicketKeys);
      },
      confirmEmptyTrash: () => {
        void emptyTrash();
      },
      dismiss: () => {
        bulkTicketDialog.value = undefined;
        dependencies.bulkTicketKeys = [];
      },
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.openEmptyTrash.selector, () => {
      openEmptyTrash();
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', TICKET_SELECTION_TARGETS.ticketCloseReasonField.selector, (_event, target) => {
      setTicketCloseReason((target as Control).value as TicketCloseReason);
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'input',
      TICKET_SELECTION_TARGETS.ticketCloseTargetSearchField.selector,
      (_event, target) => {
        // The field keeps the live query; dialog state and the search catch up per typing pause (HS2-9CWDSB).
        closeTargetSearchInput.schedule((target as Control).value);
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'focusout', TICKET_SELECTION_TARGETS.ticketCloseTargetSearchField.selector, () => {
      closeTargetSearchInput.flush();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.selectTicketCloseTarget.selector, (_event, target) => {
      closeTargetSearchInput.cancel();
      const current = ticketCloseDialog.value,
        candidate = current?.candidates.find((item) => duplicateTargetKey(item) === data(target).itemId);
      if (current && candidate)
        ticketCloseDialog.value = { ...current, selected: candidate, query: '', candidates: [], error: '' };
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.clearTicketCloseTarget.selector, () => {
      const current = ticketCloseDialog.value;
      if (!current) return;
      ticketCloseDialog.value = { ...current, selected: undefined, query: '', candidates: [], error: '' };
      queueMicrotask(() => document.querySelector<Control>('[name="ticket-close-target-search"]')?.focus());
    }),
  );
  lifetime.add(
    delegate(document.body, 'submit', TICKET_SELECTION_ACTIONS.submitTicketClose.selector, (event) => {
      event.preventDefault();
      closeTargetSearchInput.cancel();
      void submitTicketClose();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.cancelTicketClose.selector, () => {
      closeTargetSearchInput.cancel();
      closeTicketCloseDialog();
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'kui-request-close',
      TICKET_SELECTION_TARGETS.ticketCloseDialog.selector,
      (event, target) => {
        if (event.composedPath()[0] !== target) return;
        closeTargetSearchInput.cancel();
        closeTicketCloseDialog();
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.openDuplicateTarget.selector, (_event, target) => {
      dependencies.ticketLinkReturnFocus = target as HTMLElement;
      void openDuplicateTarget(data(target).targetId ?? data(target).itemId!, target);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.openFollowUpTarget.selector, (_event, target) => {
      dependencies.ticketLinkReturnFocus = target as HTMLElement;
      void openDuplicateTarget(data(target).targetId!);
    }),
  );
  lifetime.add(
    delegate(document.body, 'input', TICKET_SELECTION_TARGETS.notWorkingNoteField.selector, (_event, target) => {
      // The textarea keeps the live draft; the note, session persistence, and dialog render catch
      // up once typing pauses or the field loses focus (HS2-9CWDSB).
      notWorkingNoteInput.schedule((target as HTMLTextAreaElement).value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'focusout', TICKET_SELECTION_TARGETS.notWorkingNoteField.selector, () => {
      notWorkingNoteInput.flush();
    }),
  );
  lifetime.add(
    // The Kerf FilePickerTrigger and FileDropZone report browsed and zone-dropped files (HS2-RB7KXZ).
    routeFilePicker(document.body, PENDING_ATTACHMENT_PICKER, (files) => {
      void addNotWorkingFiles(files);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.removeNotWorkingAttachment.selector, (_event, target) => {
      const id = data(target).pendingAttachmentId;
      if (id)
        void draftFiles
          .remove(draftScope('not-working', notWorkingTarget.value.projectId), [id])
          .catch(() => undefined);
      notWorkingFiles.value = notWorkingFiles.value.filter((item) => item.id !== id);
      notWorkingUnrestoredFiles.value = notWorkingUnrestoredFiles.value.filter((item) => item.id !== id);
      scheduleProjectSessionPersistence();
    }),
  );
  function overNotWorkingDropzone(event: Event, target: Element) {
    event.preventDefault();
    (target as HTMLElement).dataset.dragging = 'true';
  }
  // HS2-1CW64N: entering accepts too, for WebKit's enter-only move onto a child (as HS2-SSD28G).
  lifetime.add(
    delegate(document.body, 'dragenter', TICKET_SELECTION_TARGETS.notWorkingDropzone.selector, overNotWorkingDropzone),
  );
  lifetime.add(
    delegate(document.body, 'dragover', TICKET_SELECTION_TARGETS.notWorkingDropzone.selector, overNotWorkingDropzone),
  );
  lifetime.add(
    delegate(document.body, 'dragleave', TICKET_SELECTION_TARGETS.notWorkingDropzone.selector, (_event, target) => {
      delete (target as HTMLElement).dataset.dragging;
    }),
  );
  lifetime.add(
    delegate(document.body, 'drop', TICKET_SELECTION_TARGETS.notWorkingDropzone.selector, (event, target) => {
      event.preventDefault();
      delete (target as HTMLElement).dataset.dragging;
      // A drop on the Kerf FileDropZone is staged once, by its own wiring.
      if ((event.target as Element).closest('[data-component="file-drop-zone"]')) return;
      const files = (event as DragEvent).dataTransfer?.files;
      if (files?.length) void addNotWorkingFiles(files);
    }),
  );
  lifetime.add(
    delegate(document.body, 'submit', TICKET_SELECTION_ACTIONS.submitNotWorking.selector, (event) => {
      event.preventDefault();
      notWorkingNoteInput.flush();
      void submitNotWorking();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', TICKET_SELECTION_ACTIONS.cancelNotWorking.selector, () => {
      notWorkingNoteInput.cancel();
      closeNotWorking();
    }),
  );
  // A dismissed report drops a note still waiting for its pause, so it never refills the reset draft
  // or the saved session (HS2-VX4PW6).
  // Close and Escape ask Kerf's DialogSurface to close (HS2-9HDSJB). A submission in flight refuses (the
  // panel pulses) so its report and any failure stay on screen; otherwise the report closes in this
  // turn, so the controlled-open pass closes the dialog instead of reopening it.
  lifetime.add(
    delegateCapture(
      document.body,
      'kui-request-close',
      TICKET_SELECTION_TARGETS.notWorkingDialog.selector,
      (event, dialog) => {
        if (event.target !== dialog) return;
        if (notWorkingSubmitting.value) {
          event.preventDefault();
          return;
        }
        notWorkingNoteInput.cancel();
        if (notWorkingTarget.value.slug) closeNotWorking();
      },
    ),
  );
  return () => {
    lifetime.dispose();
  };
}
