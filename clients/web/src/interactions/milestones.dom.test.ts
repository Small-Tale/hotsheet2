import { describe, expect, it, vi } from 'vitest';

import type { MilestoneMember } from '../api';
import { createMilestoneWorkspace } from '../features/milestone-workspace';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { wireMilestones } from './milestones';

/** An inspector signal row as `milestone-inspector.tsx` renders it, inside the delegated root. */
function inspectorRow(member: MilestoneMember) {
  const root = document.createElement('div'),
    row = document.createElement('button');
  row.setAttribute('data-action', MILESTONE_ACTIONS.openTicket.value);
  row.dataset.ticketQualifiedId = `${member.connection_id}:${member.id}`;
  row.dataset.ticketConnectionId = member.connection_id;
  row.dataset.ticketId = member.id;
  row.dataset.milestoneTicketSlug = member.slug;
  row.dataset.milestoneTicketTitle = member.title;
  row.innerHTML = '<span>label</span>';
  root.append(row);
  document.body.replaceChildren(root);
  return { root, row };
}

describe('milestone inspector ticket activation (HS2-Q4BW16)', () => {
  it('hands the row’s source-qualified member to openTicket, again after another activation', () => {
    const openTicket = vi.fn<(member: MilestoneMember, trigger: HTMLElement) => void>();
    const first = { connection_id: 'git', id: '01A', slug: 'HS-1', title: 'Publish the notes' };
    const { root, row } = inspectorRow(first);
    const dispose = wireMilestones(root, {
      workspace: createMilestoneWorkspace({
        project: () => undefined,
        client: () => undefined,
        listing: () => undefined,
        refresh: () => undefined,
      } as never),
      enter: () => undefined,
      inspect: () => undefined,
      showTickets: () => undefined,
      openTicket,
      refresh: () => undefined,
    });
    row.querySelector('span')!.click();
    row.click();
    expect(openTicket).toHaveBeenCalledTimes(2);
    expect(openTicket).toHaveBeenNthCalledWith(1, first, row);
    dispose();
    row.click();
    expect(openTicket).toHaveBeenCalledTimes(2);
  });

  it('ignores a row without a source-qualified identity', () => {
    const openTicket = vi.fn();
    const { root, row } = inspectorRow({ connection_id: '', id: '01A', slug: 'HS-1', title: 'T' });
    const dispose = wireMilestones(root, {
      workspace: createMilestoneWorkspace({} as never),
      enter: () => undefined,
      inspect: () => undefined,
      showTickets: () => undefined,
      openTicket,
      refresh: () => undefined,
    });
    row.click();
    expect(openTicket).not.toHaveBeenCalled();
    dispose();
  });
});
