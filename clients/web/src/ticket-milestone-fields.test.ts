import { describe, expect, it } from 'vitest';

import type { Capabilities, MilestoneSearchSummary } from './api';
import {
  milestoneAssignmentChoices,
  milestoneSelectionDisabledReason,
  ticketMilestoneFields,
} from './ticket-milestone-fields';

const open: MilestoneSearchSummary = {
  id: 'release',
  title: 'Release',
  state: 'open',
  named: true,
  due_on: '2030-12-18',
};
const supported = { update: true, milestones: true, due_dates: true } as Capabilities;
const ticket = { qualified_id: 'git:1', milestone: open.id };

describe('HS2-Y9V4NB ticket milestone fields', () => {
  it('uses the earlier deadline, gives ties to the ticket, and ignores a closed milestone', () => {
    const read = (due_on?: string, state: MilestoneSearchSummary['state'] = 'open') =>
      ticketMilestoneFields('project', { ...ticket, due_on }, supported, [{ ...open, state }], true);
    expect(read()).toMatchObject({ dueDate: open.due_on, dueDateSource: 'milestone' });
    expect(read('2030-12-10')).toMatchObject({ dueDate: '2030-12-10', dueDateSource: 'ticket' });
    expect(read(open.due_on).dueDateSource).toBe('ticket');
    expect(read('2030-12-19').dueDateSource).toBe('milestone');
    expect(read('2030-12-19', 'closed')).toMatchObject({ dueDate: '2030-12-19', dueDateSource: 'ticket' });
    expect(read(undefined, 'closed').dueDate).toBeUndefined();
  });

  it('disables milestone and due-date edits independently and requires every source for bulk assignment', () => {
    const capabilities = { ...supported, milestones: false };
    const fields = ticketMilestoneFields('project', ticket, capabilities, [open], true);
    expect(fields.milestoneDisabledReason).toMatch(/does not support milestones/);
    expect(fields.dueDisabledReason).toBeUndefined();
    expect(
      milestoneSelectionDisabledReason([{ connection_id: 'git' }, { connection_id: 'other' }], (id) =>
        id === 'git' ? supported : capabilities,
      ),
    ).toMatch(/selected sources/);
  });

  it('offers open named milestones and preserves a saved link through registry changes', () => {
    const archived: MilestoneSearchSummary = { ...open, id: 'archive', title: 'Archive', state: 'closed' };
    const unknown: MilestoneSearchSummary = { ...open, id: 'unknown', state: 'unknown', named: false };
    const items = [open, archived, unknown];
    expect(milestoneAssignmentChoices(items).map((choice) => choice.value)).toEqual(['', open.id]);
    expect(milestoneAssignmentChoices(items, archived.id).at(-1)).toEqual({ value: archived.id, label: 'Archive' });
    expect(milestoneAssignmentChoices([], open.id).at(-1)?.label).toBe('Unavailable milestone');
  });
});
