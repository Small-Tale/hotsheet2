import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { TICKET_SELECTION_ACTIONS, TICKET_SELECTION_TARGETS } from '../interaction-attrs/ticket-selection';

interface TicketScheduleBindings {
  readonly openSingle: (projectId: string, ticketId: string, field: 'milestone' | 'due_on') => void;
  readonly clearMilestone: (projectId: string, ticketId: string) => void;
  readonly change: (value: string) => void;
  readonly cancel: () => void;
  readonly submit: () => void;
}

export function wireTicketSchedule(root: HTMLElement, bindings: TicketScheduleBindings): () => void {
  const lifetime = createScope();
  function ticketAction(
    action: typeof TICKET_SELECTION_ACTIONS.openTicketMilestone.selector,
    run: (projectId: string, ticketId: string) => void,
  ) {
    lifetime.add(
      delegate(root, 'click', action, (_event, target) => {
        const scope = target.closest<HTMLElement>('[data-schedule-project][data-schedule-ticket]');
        const projectId = scope?.dataset.scheduleProject;
        const ticketId = scope?.dataset.scheduleTicket;
        if (projectId && ticketId) run(projectId, ticketId);
      }),
    );
  }
  ticketAction(TICKET_SELECTION_ACTIONS.openTicketMilestone.selector, (project, ticket) => {
    bindings.openSingle(project, ticket, 'milestone');
  });
  ticketAction(TICKET_SELECTION_ACTIONS.openTicketDueDate.selector, (project, ticket) => {
    bindings.openSingle(project, ticket, 'due_on');
  });
  ticketAction(TICKET_SELECTION_ACTIONS.clearTicketMilestone.selector, bindings.clearMilestone);
  for (const eventType of ['input', 'change'] as const) {
    lifetime.add(
      delegate(root, eventType, TICKET_SELECTION_ACTIONS.changeTicketSchedule.selector, (event, target) => {
        const input =
          event.target instanceof HTMLInputElement ? event.target : (target as HTMLElement & { value?: string });
        if (typeof input.value === 'string') bindings.change(input.value);
      }),
    );
  }
  lifetime.add(
    delegate(root, 'submit', TICKET_SELECTION_ACTIONS.submitTicketSchedule.selector, (event) => {
      event.preventDefault();
      bindings.submit();
    }),
  );
  lifetime.add(delegate(root, 'click', TICKET_SELECTION_ACTIONS.cancelTicketSchedule.selector, bindings.cancel));
  lifetime.add(
    delegate(root, 'kui-request-close', TICKET_SELECTION_TARGETS.ticketScheduleDialog.selector, (event, target) => {
      if (event.target === target) bindings.cancel();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
