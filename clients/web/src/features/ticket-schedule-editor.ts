import { signal } from 'kerfjs';

import type { Capabilities, MilestoneSearchListing, TicketRow } from '../api';
import {
  milestoneAssignmentChoices,
  milestoneSelectionDisabledReason,
  type TicketScheduleDialogState,
  UNSELECTED_MILESTONE,
} from '../ticket-milestone-fields';
import type { TicketPatch } from '../ticket-operations';

interface ScheduleTicket {
  projectId: string;
  ticket: TicketRow;
  capabilities?: Capabilities;
  editable: boolean;
  save: (patch: TicketPatch) => Promise<boolean>;
}

interface TicketScheduleEditorDependencies {
  activeTicket: () => ScheduleTicket | undefined;
  bulkTargets: (slugs: readonly string[]) => { projectId: string; tickets: TicketRow[] } | undefined;
  capabilitiesFor: (connectionId: string) => Capabilities | undefined;
  listing: (projectId: string) => MilestoneSearchListing | undefined;
  saveBulk: (slugs: string[], milestone: string | null) => Promise<boolean>;
}

export function createTicketScheduleEditor(deps: TicketScheduleEditorDependencies) {
  type Target = { projectId: string; ticketId: string } | { projectId: string; slugs: string[] };
  const draft = signal<(TicketScheduleDialogState & { target: Target }) | undefined>(undefined);

  function ticketFor(projectId: string, ticketId: string, field: 'milestone' | 'due_on') {
    const active = deps.activeTicket();
    const available = field === 'milestone' ? active?.capabilities?.milestones : active?.capabilities?.due_dates;
    if (active?.projectId === projectId && active.ticket.qualified_id === ticketId && active.editable && available)
      return active;
  }

  function openSingle(projectId: string, ticketId: string, field: 'milestone' | 'due_on') {
    const active = ticketFor(projectId, ticketId, field);
    if (!active || draft.peek()?.busy) return;
    draft.value = {
      kind: 'schedule',
      field,
      count: 1,
      value: active.ticket[field] ?? '',
      target: { projectId, ticketId },
    };
  }

  function openBulk(slugs: readonly string[]) {
    const selected = deps.bulkTargets(slugs);
    if (!selected?.tickets.length || draft.peek()?.busy) return;
    if (milestoneSelectionDisabledReason(selected.tickets, deps.capabilitiesFor)) return;
    const value = selected.tickets[0].milestone ?? '';
    draft.value = {
      kind: 'schedule',
      field: 'milestone',
      count: selected.tickets.length,
      value: selected.tickets.every((ticket) => (ticket.milestone ?? '') === value) ? value : UNSELECTED_MILESTONE,
      target: { projectId: selected.projectId, slugs: selected.tickets.map((ticket) => ticket.slug) },
    };
  }

  function presentation() {
    const current = draft.value;
    if (!current) return;
    if (current.field === 'due_on') return current;
    const registry = deps.listing(current.target.projectId);
    const choices = milestoneAssignmentChoices(
      registry?.milestones ?? [],
      current.value === UNSELECTED_MILESTONE ? '' : current.value,
    );
    return {
      ...current,
      choices:
        current.value === UNSELECTED_MILESTONE
          ? [{ value: UNSELECTED_MILESTONE, label: 'Choose a milestone', disabled: true }, ...choices]
          : choices,
    };
  }

  function change(value: string) {
    const current = draft.peek();
    if (current && !current.busy && current.value !== value) draft.value = { ...current, value, error: undefined };
  }

  function cancel() {
    if (!draft.peek()?.busy) draft.value = undefined;
  }

  async function submit() {
    const current = draft.peek();
    if (!current || current.busy || current.value === UNSELECTED_MILESTONE) return;
    const saving = { ...current, busy: true, error: undefined };
    draft.value = saving;
    const { target, field } = current;
    const value = current.value || null;
    let saved = false;
    if ('slugs' in target) {
      const selected = deps.bulkTargets(target.slugs);
      if (selected?.projectId === target.projectId && selected.tickets.length === target.slugs.length)
        saved = await deps.saveBulk(target.slugs, value);
    } else {
      const active = ticketFor(target.projectId, target.ticketId, field);
      if (active) saved = (active.ticket[field] ?? null) === value || (await active.save({ [field]: value }));
    }
    if (draft.peek() === saving)
      draft.value = saved
        ? undefined
        : { ...current, error: 'Could not save this change. Check the ticket and try again.' };
  }

  async function clearMilestone(projectId: string, ticketId: string) {
    const active = ticketFor(projectId, ticketId, 'milestone');
    if (active?.ticket.milestone) await active.save({ milestone: null });
  }

  function needsRegistry(projectId: string): boolean {
    const current = draft.peek();
    return current?.field === 'milestone' && current.target.projectId === projectId;
  }

  return { openSingle, openBulk, presentation, change, cancel, submit, clearMilestone, needsRegistry };
}
