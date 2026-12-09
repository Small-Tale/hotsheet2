import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneMember } from '../api';
import type { MenuTrigger } from '../context-menu-position';
import type { createMilestoneWorkspace, MilestoneDialogKind } from '../features/milestone-workspace';
import { insideMilestoneSignals, MILESTONE_ACTIONS, MILESTONE_DIALOG_TARGET } from '../interaction-attrs/milestones';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';

type MilestoneWorkspace = ReturnType<typeof createMilestoneWorkspace>;

/**
 * The member a milestone inspector card stands for, from the shared card's own identity
 * (`connection_id:id` and slug); its accessible name is `<slug>: <title>`.
 */
export function signalCardMember(card: HTMLElement): MilestoneMember | undefined {
  if (!insideMilestoneSignals(card)) return undefined;
  const qualified = card.dataset.ticketQualifiedId,
    slug = card.dataset.ticketSlug,
    split = qualified?.lastIndexOf(':') ?? -1;
  if (!qualified || !slug || split <= 0) return undefined;
  const label = card.getAttribute('aria-label') ?? '',
    title = label.startsWith(`${slug}: `) ? label.slice(slug.length + 2) : slug;
  return { connection_id: qualified.slice(0, split), id: qualified.slice(split + 1), slug, title };
}

export function wireMilestones(
  root: HTMLElement,
  bindings: {
    workspace: MilestoneWorkspace;
    showTickets: (id: string) => void;
    /** Open an inspector row's ticket by its source-qualified identity (HS2-Q4BW16). */
    openTicket: (member: MilestoneMember, trigger: HTMLElement) => void;
    /**
     * Open the ticket context menu for an inspector card's ticket at a viewport point (HS2-9WXBGF), or
     * anchored to the keyboard-focused card, which gets focus back on dismissal (HS2-PR3HXJ).
     */
    openTicketMenu?: (member: MilestoneMember, x: number, y: number, trigger?: MenuTrigger) => void;
  },
): () => void {
  const lifetime = createScope(),
    workspace = bindings.workspace,
    commands = [
      [MILESTONE_ACTIONS.edit, 'edit'],
      [MILESTONE_ACTIONS.editDue, 'due'],
      [MILESTONE_ACTIONS.close, 'close'],
      [MILESTONE_ACTIONS.move, 'move'],
      [MILESTONE_ACTIONS.delete, 'delete'],
    ] as const satisfies readonly (readonly [{ selector: string }, MilestoneDialogKind])[];
  const commandId = (target: HTMLElement) =>
    target.closest<HTMLElement>('[data-milestone-command-id]')?.dataset.milestoneCommandId;
  for (const dispose of [
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.create.selector, () => {
      workspace.open('new');
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.showTickets.selector, (_event, target) => {
      const id = commandId(target);
      if (id) bindings.showTickets(id);
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.openTicket.selector, (_event, target) => {
      const { ticketConnectionId, ticketId, milestoneTicketSlug, milestoneTicketTitle } = target.dataset;
      if (ticketConnectionId && ticketId && milestoneTicketSlug)
        bindings.openTicket(
          {
            connection_id: ticketConnectionId,
            id: ticketId,
            slug: milestoneTicketSlug,
            title: milestoneTicketTitle ?? milestoneTicketSlug,
          },
          target,
        );
    }),
    // The inspector's shared ticket cards open the linked reader by click, Enter or Space (HS2-TB9YAR).
    delegate<HTMLElement>(root, 'click', TICKET_SELECTION_ACTIONS.selectTicketRow.selector, (_event, target) => {
      const member = signalCardMember(target);
      if (member) bindings.openTicket(member, target);
    }),
    delegate<HTMLElement>(root, 'keydown', TICKET_SELECTION_ACTIONS.selectTicketRow.selector, (event, target) => {
      const key = (event as KeyboardEvent).key;
      if (key !== 'Enter' && key !== ' ') return;
      const member = signalCardMember(target);
      if (!member) return;
      event.preventDefault();
      bindings.openTicket(member, target);
    }),
    // HS2-9WXBGF: the inspector card offers the ticket context menu for its own ticket, without
    // selecting it in the workspace. A keyboard-invoked menu has no pointer, so it opens at the card.
    delegate<HTMLElement>(root, 'contextmenu', TICKET_SELECTION_ACTIONS.selectTicketRow.selector, (event, target) => {
      const member = signalCardMember(target);
      if (!member || !bindings.openTicketMenu) return;
      event.preventDefault();
      const pointer = event as MouseEvent,
        box = target.getBoundingClientRect(),
        keyboard = pointer.clientX === 0 && pointer.clientY === 0,
        x = keyboard ? box.left + 16 : pointer.clientX,
        y = keyboard ? box.top + Math.min(box.height, 32) : pointer.clientY;
      bindings.openTicketMenu(member, x, y);
    }),
    // HS2-PR3HXJ: WebKit sends no keyboard `contextmenu`, so Shift+F10 or the context-menu key opens the
    // card's menu below the focused card.
    wireKeyboardContextMenu(root, TICKET_SELECTION_ACTIONS.selectTicketRow.selector, (card, keyboard) => {
      const member = signalCardMember(card);
      if (!member || !bindings.openTicketMenu) return false;
      const anchor = keyboardMenuTrigger(card, keyboard);
      bindings.openTicketMenu(member, anchor.x, anchor.y, anchor.trigger);
      return true;
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.toggleClosed.selector, () => {
      workspace.closedExpanded.value = !workspace.closedExpanded.peek();
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.reopen.selector, (_event, target) => {
      const id = commandId(target);
      if (id) void workspace.reopen(id);
    }),
    delegate<HTMLElement>(root, 'submit', MILESTONE_ACTIONS.submit.selector, (event, form) => {
      event.preventDefault();
      if (form instanceof HTMLFormElement) void workspace.submit(new FormData(form));
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.clearDue.selector, () => {
      const current = workspace.dialog.peek();
      // WebKit can leave the segmented date editor invalid after setting input.value to ''.
      // Reset the native control when the person explicitly clears the draft.
      if (current && !current.busy) workspace.dialog.value = { ...current, dueReset: (current.dueReset ?? 0) + 1 };
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.cancel.selector, () => {
      workspace.cancel();
    }),
    delegate<HTMLElement>(root, 'kui-request-close', MILESTONE_DIALOG_TARGET.selector, (event) => {
      if (workspace.dialog.peek()?.busy) event.preventDefault();
      else workspace.cancel();
    }),
  ])
    lifetime.add(dispose);
  for (const [action, kind] of commands)
    lifetime.add(
      delegate<HTMLElement>(root, 'click', action.selector, (_event, target) => {
        const id = commandId(target);
        if (id) workspace.open(kind, id);
      }),
    );
  return () => {
    lifetime.dispose();
  };
}
