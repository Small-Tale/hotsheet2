import { describe, expect, it } from 'vitest';

import { departConfirmation, shortCommit, TRAIN_BLOCKED_TEXT, trainLines } from './worker-train';
import type { WorkerTrain } from './worker-view-model';

const base: WorkerTrain = {
  scheduled: false,
  open_departure: null,
  next_departure_at: null,
  ready_batch: null,
  ready_commit: null,
  pending_tickets: [],
  blocked: null,
  last_train: null,
};
const time = (seconds: number) => `t${seconds}`;

describe('HS2-15VJSS Release Train lines', () => {
  it('words each departure state, comparing the scheduled instant locally', () => {
    expect(trainLines(base, 100, time)).toMatchObject({ state: 'Departs only on command', canDepart: true });
    expect(trainLines({ ...base, scheduled: true }, 100, time).state).toBe('No upcoming scheduled departure');
    const scheduled = { ...base, scheduled: true, next_departure_at: 200 };
    expect(trainLines(scheduled, 100, time).state).toBe('Next departure t200');
    expect(trainLines(scheduled, 200, time).state).toBe('Departure due since t200');
    const open = {
      ...scheduled,
      open_departure: { id: 'schedule-x', source: 'schedule' as const, at: 150, coalesced: 0 },
    };
    expect(trainLines(open, 160, time)).toMatchObject({ state: 'Departure open since t150', canDepart: false });
    expect(trainLines({ ...open, open_departure: { ...open.open_departure, coalesced: 1 } }, 160, time).state).toBe(
      'Departure open since t150 · includes 1 missed departure',
    );
    expect(trainLines({ ...open, open_departure: { ...open.open_departure, coalesced: 3 } }, 160, time).state).toBe(
      'Departure open since t150 · includes 3 missed departures',
    );
  });

  it('names the green tip, pending tickets, the blocked reason only while open, and the last train', () => {
    const lines = trainLines(
      {
        ...base,
        ready_commit: '0123456789abcdef',
        pending_tickets: ['HS2-AAAAAA', 'HS2-BBBBBB'],
        blocked: 'red_tip',
        last_train: 'command-9',
      },
      0,
      time,
    );
    expect(lines).toMatchObject({
      tip: '0123456',
      pending: 'Pending: HS2-AAAAAA, HS2-BBBBBB',
      blocked: null,
      last: 'command-9',
    });
    const open = { ...base, open_departure: { id: 'command-1', source: 'command' as const, at: 1, coalesced: 0 } };
    for (const blocked of ['red_tip', 'tip_in_ci', 'no_staged_work'] as const)
      expect(trainLines({ ...open, blocked }, 2, time).blocked).toBe(TRAIN_BLOCKED_TEXT[blocked]);
    expect(TRAIN_BLOCKED_TEXT).toEqual({
      red_tip: 'Red staged tip needs correction',
      tip_in_ci: 'Staging CI in progress',
      no_staged_work: 'No staged work yet',
    });
    expect(trainLines(base, 0, time)).toMatchObject({ tip: null, pending: 'No pending tickets', last: null });
    expect(shortCommit('abc')).toBe('abc');
  });

  it('asks before departing and names the tickets the train carries', () => {
    expect(departConfirmation({ ...base, pending_tickets: ['HS2-AAAAAA'] })).toEqual({
      title: 'Depart the release train now?',
      message:
        'Main advances to the newest green staged tip once the integrator promotes it, carrying HS2-AAAAAA. Tickets still in CI or red wait for the next train.',
      confirmLabel: 'Depart Now',
    });
    expect(departConfirmation(base).message).toBe(
      'No staged work is pending. The departure stays open and the train leaves with the first green staged tip.',
    );
  });
});
