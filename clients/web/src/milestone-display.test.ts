import { describe, expect, it } from 'vitest';

import type { MilestoneSignal, MilestoneSummary } from './api';
import {
  milestoneMemberLink,
  milestoneProgressText,
  milestoneSignals,
  signalTickets,
  splitMilestones,
  uniqueSignalTickets,
} from './milestone-display';
import { defined } from './test-defined';

function milestone(id: string, state: MilestoneSummary['state'], due?: string): MilestoneSummary {
  return {
    id,
    title: id,
    due_on: due,
    state,
    duplicate: false,
    named: state !== 'unknown',
    rollup: {
      progress: { members: 0, not_started: 0, started: 0, awaiting_ci: 0, finished: 0, dropped: 0, unavailable: [] },
      risk: [],
      clarity: [],
      health: 'on_track',
      overdue: false,
      open_members: [],
    },
  };
}

describe('milestone display (HS2-NSVKGE)', () => {
  it('sorts each disclosure by date with undated and unknown milestones last', () => {
    const input = [
      milestone('unknown', 'unknown'),
      milestone('later', 'open', '2027-01-03'),
      milestone('closed', 'closed', '2026-11-15'),
      milestone('earlier', 'open', '2027-01-02'),
    ];
    expect(splitMilestones(input)).toEqual({
      open: [input[3], input[1], input[0]],
      closed: [input[2]],
    });
    expect(milestoneProgressText(defined(input[3]).rollup.progress)).toBe('No tickets');
    expect(milestoneProgressText({ ...defined(input[3]).rollup.progress, members: 2, finished: 1 })).toBe(
      '1 of 2 finished',
    );
  });

  it('counts unique source-qualified tickets as it reports each signal', () => {
    const ticket = { id: 'ticket', connection_id: 'store-a', slug: 'SYN-1', title: 'Release notes' };
    const flag = (code: string, connection = ticket.connection_id): MilestoneSignal => ({
      code,
      detail: code,
      ticket: { ...ticket, connection_id: connection },
    });
    const target = milestone('release', 'open');
    target.rollup.risk = [flag('blocked'), flag('stale'), flag('overdue'), flag('overdue', 'store-b')];
    const { blocked, atRisk } = milestoneSignals(target);
    expect(blocked).toHaveLength(1);
    expect(atRisk).toHaveLength(3);
    expect(uniqueSignalTickets(atRisk)).toBe(2);
  });
});

describe('milestoneMemberLink (HS2-Q4BW16)', () => {
  it('opens a member by its source-qualified identity in the milestone project', () => {
    const project = { id: 'checkout-a', name: 'Launchpad' };
    expect(
      milestoneMemberLink(project, { connection_id: 'git', id: '01ABC', slug: 'HS-1', title: 'Sign the installer' }),
    ).toEqual({
      projectId: 'checkout-a',
      projectName: 'Launchpad',
      ticketId: '01ABC',
      qualifiedId: 'git:01ABC',
      connectionId: 'git',
      slug: 'HS-1',
      title: 'Sign the installer',
    });
    // The same slug in another source stays distinct.
    expect(
      milestoneMemberLink(project, { connection_id: 'github-1', id: '42', slug: 'HS-1', title: 'Other' }).qualifiedId,
    ).toBe('github-1:42');
  });

  it('groups a section’s signals by ticket, joining reasons and keeping the most severe tone (HS2-TB9YAR)', () => {
    const ticket = { id: 'ticket', connection_id: 'store-a', slug: 'SYN-1', title: 'Release notes' };
    const flag = (code: string, connection = ticket.connection_id): MilestoneSignal => ({
      code,
      detail: `${code} reason`,
      ticket: { ...ticket, connection_id: connection },
    });
    expect(signalTickets([])).toEqual([]);
    const grouped = signalTickets([flag('stale'), flag('overdue'), flag('low_confidence'), flag('stale', 'store-b')]);
    expect(grouped.map(({ key, codes, detail, tone }) => ({ key, codes, detail, tone }))).toEqual([
      {
        key: 'store-a:ticket',
        codes: ['stale', 'overdue', 'low_confidence'],
        detail: 'stale reason · overdue reason · low_confidence reason',
        tone: 'danger',
      },
      { key: 'store-b:ticket', codes: ['stale'], detail: 'stale reason', tone: 'warning' },
    ]);
    expect(signalTickets([flag('feedback_needed')])[0]?.tone).toBe('neutral');
    expect(signalTickets([flag('blocked')])[0]?.tone).toBe('warning');
  });
});
