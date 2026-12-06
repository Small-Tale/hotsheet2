import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneMember } from '../api';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { revealContextPopupMenu, viewportSafePointerPosition } from '../context-menu-position';
import type { createMilestoneWorkspace, MilestoneDialogKind } from '../features/milestone-workspace';
import { MILESTONE_ACTIONS, MILESTONE_DIALOG_TARGET } from '../interaction-attrs/milestones';

type MilestoneWorkspace = ReturnType<typeof createMilestoneWorkspace>;

export function wireMilestones(
  root: HTMLElement,
  bindings: {
    workspace: MilestoneWorkspace;
    enter: () => void;
    inspect: (id: string, trigger: HTMLElement) => void;
    showTickets: (id: string) => void;
    /** Open an inspector row's ticket by its source-qualified identity (HS2-Q4BW16). */
    openTicket: (member: MilestoneMember, trigger: HTMLElement) => void;
    refresh: () => void;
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
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.openView.selector, () => {
      bindings.enter();
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.create.selector, () => {
      workspace.open('new');
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.select.selector, (_event, target) => {
      const id = target.dataset.milestoneId;
      if (id) bindings.inspect(id, target);
    }),
    delegate<HTMLElement>(root, 'dblclick', '[data-milestone-id]', (_event, target) => {
      const id = target.dataset.milestoneId;
      if (id) bindings.showTickets(id);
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
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.toggleClosed.selector, () => {
      workspace.closedExpanded.value = !workspace.closedExpanded.peek();
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.refresh.selector, () => {
      bindings.refresh();
    }),
    delegate<HTMLElement>(root, 'click', MILESTONE_ACTIONS.reopen.selector, (_event, target) => {
      const id = commandId(target);
      if (id) void workspace.reopen(id);
    }),
    delegate<HTMLElement>(root, 'contextmenu', '[data-milestone-id]', (event, target) => {
      const id = target.dataset.milestoneId;
      if (!id || !workspace.canEdit(id)) return;
      event.preventDefault();
      workspace.contextMenu.value = {
        id,
        ...viewportSafePointerPosition(
          event instanceof MouseEvent ? event.clientX : target.getBoundingClientRect().left,
          event instanceof MouseEvent ? event.clientY : target.getBoundingClientRect().bottom,
          window.innerWidth,
          window.innerHeight,
        ),
      };
      revealContextPopupMenu('milestone', undefined, root);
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
    wireContextMenuDismissal(root, [
      {
        surface: 'milestone',
        isOpen: () => Boolean(workspace.contextMenu.peek()),
        stateToken: () => workspace.contextMenu.peek(),
        close: () => {
          workspace.contextMenu.value = undefined;
        },
        hide: true,
      },
    ]),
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
