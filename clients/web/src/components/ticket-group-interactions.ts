import { closedPopupMenuRoot } from '@kerfjs/ui/popup-menu';
import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type MenuTrigger, menuTriggerAnchor, viewportSafePointerPosition } from '../context-menu-position';
import { coalescedDraft, scheduleDraft } from '../draft-input-coalescing';
import { TICKET_GROUP_ACTIONS, TICKET_GROUP_TARGETS } from '../interaction-attrs/ticket-groups';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import { insideOrchestrationView } from './orchestration-timeline-interactions';
import type { TicketSelectionIntent } from './ticket-selection';

/**
 * Side effects for ticket group headers, the group header menu, and the group name dialog
 * (HS2-WZ3JGZ, HS2-TX17CM, HS2-8CDFKR). Production passes the ticket groups controller; the UX
 * demo passes fixture state, so both run the same handlers.
 */
export interface TicketGroupBindings {
  /** Collapse or expand a group. */
  readonly toggle: (group: string) => void;
  /**
   * Open the group header menu at a viewport point, for the group's container in `scope`. The overflow
   * button passes itself as the `trigger` the menu anchors to (HS2-52JZA3).
   */
  readonly openMenu: (group: string, x: number, y: number, scope: string, trigger?: MenuTrigger) => void;
  /** Select every ticket the group shows in `scope`: the list, or one board column (HS2-EYEGDQ). */
  readonly selectAll: (group: string, scope: string) => void;
  /**
   * A primary click on the group's frame, outside its rows and header controls (HS2-3GHMPB): select
   * the group's members in that container, replacing, toggling (Cmd/Ctrl) or extending (Shift).
   */
  readonly selectFrame: (group: string, scope: string, frame: HTMLElement, intent: TicketSelectionIntent) => void;
  /** Move Group to › a status: the group's members in `scope` move to that column (HS2-4AYKJK). */
  readonly moveTo: (group: string, scope: string, status: string) => void;
  readonly rename: (group: string) => void;
  readonly ungroup: (group: string) => void;
  /** Merge every same-named duplicate group into this one (HS2-9KZSD4). */
  readonly merge: (group: string) => void;
  /**
   * The dialog's name field changed. The name reaches the app at a typing pause, focus loss, submit or
   * close, not per keystroke (HS2-VX4PW6): writing it re-renders the whole app.
   */
  readonly editName: (name: string) => void;
  /**
   * Whether `name` changes the dialog's validity (empty, or a duplicate name). Such a key publishes at
   * once, so the submit button and the error never lag the text (HS2-VX4PW6).
   */
  readonly nameChangesValidity?: (name: string) => boolean;
  readonly submitName: (name: string) => void;
  /** Cancel, or the dialog hid by any other route. */
  readonly dismissDialog: () => void;
}

const groupSelector = TICKET_GROUP_TARGETS.group.selector;
/** What a frame click never claims: a ticket row, and any control inside the group, its header's included. */
const FRAME_EXCLUSIONS = `${TICKET_SELECTION_ACTIONS.selectTicketRow.selector}, button, a, input, select, textarea, [role="button"], [data-action]`;
const groupOf = (target: Element) =>
  (target as HTMLElement).dataset.ticketGroup ?? target.closest<HTMLElement>(groupSelector)?.dataset.ticketGroup;
const scopeOf = (target: Element) => target.closest<HTMLElement>(groupSelector)?.dataset.ticketGroupScope ?? 'list';

/** The overflow button of one group container, found again after a render may have replaced it. */
function overflowButton(root: HTMLElement, group: string, scope: string): HTMLElement | undefined {
  return [...root.querySelectorAll<HTMLElement>(TICKET_GROUP_ACTIONS.openTicketGroupMenu.selector)].find(
    (button) => groupOf(button) === group && scopeOf(button) === scope,
  );
}

/** Wire ticket group headers, their menu, and the group name dialog under `root`. */
export function wireTicketGroups(root: HTMLElement, bindings: TicketGroupBindings): () => void {
  const lifetime = createScope();
  /** The overflow button that opened the group menu, which gets focus back when it closes. */
  let opener: { group: string; scope: string } | undefined;
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.toggleTicketGroup.selector, (event, target) => {
      event.stopPropagation();
      // HS2-J89JC7: the Orchestration view collapses its project groups in its own scope.
      if (insideOrchestrationView(target)) return;
      const group = groupOf(target);
      if (group) bindings.toggle(group);
    }),
  );
  lifetime.add(
    // The header's overflow button opens the same menu under itself, aligned to its trailing edge,
    // and never toggles the group (HS2-HKXSB1).
    delegate(root, 'click', TICKET_GROUP_ACTIONS.openTicketGroupMenu.selector, (event, target) => {
      event.stopPropagation();
      const group = groupOf(target);
      if (!group) return;
      const anchor = menuTriggerAnchor(target as HTMLElement);
      opener = { group, scope: scopeOf(target) };
      bindings.openMenu(group, anchor.x, anchor.y, opener.scope, anchor.trigger);
    }),
  );
  // Closing a menu the overflow button opened returns focus to that button, unless a command
  // already moved it somewhere, such as into the rename dialog (HS2-HKXSB1).
  const returnFocus = (event: Event) => {
    const menu = closedPopupMenuRoot(event);
    if (!menu?.matches(TICKET_GROUP_TARGETS.groupMenu.selector) || !opener) return;
    const { group, scope } = opener;
    opener = undefined;
    requestAnimationFrame(() => {
      const active = document.activeElement;
      if (active && active !== document.body && !menu.contains(active)) return;
      overflowButton(root, group, scope)?.focus();
    });
  };
  root.addEventListener('toggle', returnFocus, true);
  lifetime.add(() => {
    root.removeEventListener('toggle', returnFocus, true);
  });
  lifetime.add(
    delegate(root, 'contextmenu', `${groupSelector} [data-component="list-header"]`, (event, target) => {
      const group = groupOf(target);
      if (!group || insideOrchestrationView(target)) return;
      event.preventDefault();
      event.stopPropagation();
      opener = undefined;
      const pointer = event as MouseEvent,
        // A keyboard-opened context menu reports no pointer position; anchor it under the header.
        rect = target.getBoundingClientRect(),
        keyboard = pointer.clientX === 0 && pointer.clientY === 0,
        position = viewportSafePointerPosition(
          keyboard ? rect.left + 16 : pointer.clientX,
          keyboard ? rect.bottom : pointer.clientY,
          window.innerWidth,
          window.innerHeight,
        );
      bindings.openMenu(group, position.x, position.y, scopeOf(target));
    }),
  );
  // HS2-PR3HXJ: Shift+F10 or the context-menu key on a focused header control (the collapse toggle or the
  // overflow button) opens the same menu below that control, which gets focus back on dismissal. WebKit
  // sends no keyboard `contextmenu` to the path above.
  lifetime.add(
    wireKeyboardContextMenu(root, `${groupSelector} [data-component="list-header"]`, (header, keyboard) => {
      const group = groupOf(header);
      if (!group || insideOrchestrationView(header)) return false;
      opener = undefined;
      const anchor = keyboardMenuTrigger(header, keyboard);
      bindings.openMenu(group, anchor.x, anchor.y, scopeOf(header), anchor.trigger);
      return true;
    }),
  );
  lifetime.add(
    // HS2-3GHMPB: the frame (the lowered panel and its inset, outside rows and header controls)
    // selects the group's members. The keyboard path stays the menu's Select All in Group.
    delegate(root, 'click', groupSelector, (event, target) => {
      const pointer = event as MouseEvent,
        frame = target as HTMLElement,
        pressed = pointer.target as Element | null;
      if (pointer.button !== 0 || insideOrchestrationView(frame)) return;
      const excluded = pressed?.closest(FRAME_EXCLUSIONS);
      if (excluded && frame.contains(excluded)) return;
      // A nested group (none today) would claim its own frame.
      if (pressed?.closest(groupSelector) !== frame) return;
      const group = frame.dataset.ticketGroup;
      if (!group) return;
      bindings.selectFrame(group, frame.dataset.ticketGroupScope ?? 'list', frame, {
        range: pointer.shiftKey,
        toggle: pointer.metaKey || pointer.ctrlKey,
      });
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.selectTicketGroup.selector, (_event, target) => {
      const { ticketGroup, ticketGroupScope } = (target as HTMLElement).dataset;
      if (ticketGroup) bindings.selectAll(ticketGroup, ticketGroupScope ?? 'list');
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.moveTicketGroup.selector, (_event, target) => {
      const { ticketGroup, ticketGroupScope, ticketMoveStatus } = (target as HTMLElement).dataset;
      if (ticketGroup && ticketGroupScope && ticketMoveStatus)
        bindings.moveTo(ticketGroup, ticketGroupScope, ticketMoveStatus);
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.renameTicketGroup.selector, (_event, target) => {
      const group = (target as HTMLElement).dataset.ticketGroup;
      if (group) bindings.rename(group);
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.ungroupTicketGroup.selector, (_event, target) => {
      const group = (target as HTMLElement).dataset.ticketGroup;
      if (group) bindings.ungroup(group);
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.mergeTicketGroups.selector, (_event, target) => {
      const group = (target as HTMLElement).dataset.ticketGroup;
      if (group) bindings.merge(group);
    }),
  );
  const nameInput = coalescedDraft<string>((name) => {
    bindings.editName(name);
  });
  lifetime.add(() => {
    nameInput.flush();
  });
  lifetime.add(
    delegate(root, 'input', TICKET_GROUP_TARGETS.groupNameField.selector, (_event, target) => {
      const name = (target as HTMLInputElement).value;
      scheduleDraft(nameInput, name, bindings.nameChangesValidity?.(name) ?? false);
    }),
  );
  lifetime.add(
    delegate(root, 'focusout', TICKET_GROUP_TARGETS.groupNameField.selector, () => {
      nameInput.flush();
    }),
  );
  lifetime.add(
    delegate(root, 'submit', TICKET_GROUP_ACTIONS.submitTicketGroupName.selector, (event, target) => {
      event.preventDefault();
      nameInput.flush();
      bindings.submitName(
        target.querySelector<HTMLInputElement>(TICKET_GROUP_TARGETS.groupNameField.selector)?.value ?? '',
      );
    }),
  );
  lifetime.add(
    delegate(root, 'click', TICKET_GROUP_ACTIONS.cancelTicketGroupName.selector, () => {
      nameInput.cancel();
      bindings.dismissDialog();
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', TICKET_GROUP_TARGETS.groupNameDialog.selector, (event, target) => {
      // Only the dialog's own close request counts.
      if (event.target !== target) return;
      nameInput.cancel();
      bindings.dismissDialog();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
