import { describe, expect, it } from 'vitest';

import type { MilestoneSignal, MilestoneSummary } from './api';
import { milestoneProgressText, milestoneSignals, splitMilestones, uniqueSignalTickets } from './milestone-display';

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
    expect(milestoneProgressText(input[3].rollup.progress)).toBe('No tickets');
    expect(milestoneProgressText({ ...input[3].rollup.progress, members: 2, finished: 1 })).toBe('1 of 2 finished');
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
