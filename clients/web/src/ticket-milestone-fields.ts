import type { Capabilities, MilestoneSearchSummary, TicketRow } from './api';
import { dueDateText } from './orchestration-plan';

interface ScheduleMilestone extends MilestoneSearchSummary {
  rollup?: { progress: { finished: number; members: number } };
}

export interface TicketMilestoneFields {
  projectId: string;
  ticketId: string;
  milestone?: ScheduleMilestone;
  milestoneLinked: boolean;
  milestoneDisabledReason?: string;
  dueDate?: string;
  dueDateSource?: 'ticket' | 'milestone';
  dueDisabledReason?: string;
}

export function ticketMilestoneFields(
  projectId: string,
  ticket: Pick<TicketRow, 'qualified_id' | 'milestone' | 'due_on'>,
  capabilities: Capabilities | undefined,
  milestones: readonly ScheduleMilestone[],
  editable: boolean,
): TicketMilestoneFields {
  const milestone = milestones.find((item) => item.id === ticket.milestone);
  const milestoneDate = milestone?.state === 'open' ? milestone.due_on : undefined;
  const fromMilestone = milestoneDate && (!ticket.due_on || milestoneDate < ticket.due_on);
  const dueDate = fromMilestone ? milestoneDate : ticket.due_on;
  const disabled = editable ? undefined : 'This ticket is read-only.';
  return {
    projectId,
    ticketId: ticket.qualified_id,
    milestone,
    milestoneLinked: Boolean(ticket.milestone),
    milestoneDisabledReason:
      capabilities?.milestones === true ? disabled : 'This ticket source does not support milestones.',
    dueDate,
    dueDateSource: dueDate ? (fromMilestone ? 'milestone' : 'ticket') : undefined,
    dueDisabledReason: capabilities?.due_dates === true ? disabled : 'This ticket source does not support due dates.',
  };
}

export function milestoneDetail(milestone: ScheduleMilestone | undefined): string | undefined {
  if (!milestone) return undefined;
  const progress = milestone.rollup?.progress;
  return [
    milestone.state === 'closed' ? 'Closed' : undefined,
    milestone.due_on ? `Due ${dueDateText(milestone.due_on, true)}` : undefined,
    progress ? `${progress.finished} of ${progress.members} finished` : undefined,
  ]
    .filter(Boolean)
    .join(' · ');
}

export function milestoneAssignmentChoices(milestones: readonly MilestoneSearchSummary[], current = '') {
  const choices = [
    { value: '', label: 'No milestone' },
    ...milestones
      .filter((milestone) => milestone.state === 'open' && milestone.named)
      .map((milestone) => ({ value: milestone.id, label: milestone.title })),
  ];
  if (current && !choices.some((choice) => choice.value === current)) {
    const saved = milestones.find((milestone) => milestone.id === current);
    choices.push({ value: current, label: saved?.title ?? 'Unavailable milestone' });
  }
  return choices;
}

export function milestoneSelectionDisabledReason(
  tickets: readonly Pick<TicketRow, 'connection_id'>[],
  capabilitiesFor: (connection: string) => Capabilities | undefined,
): string | undefined {
  return tickets.every((ticket) => {
    const capabilities = capabilitiesFor(ticket.connection_id);
    return capabilities?.update && capabilities.milestones;
  })
    ? undefined
    : 'One or more selected sources do not support milestone updates.';
}

export interface TicketScheduleDialogState {
  kind: 'schedule';
  field: 'milestone' | 'due_on';
  count: number;
  value: string;
  busy?: boolean;
  error?: string;
}

export const UNSELECTED_MILESTONE = '__choose-a-milestone__';
