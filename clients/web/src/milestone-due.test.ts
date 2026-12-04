import { describe, expect, it } from 'vitest';

import { dueDeadlineMs } from './milestone-due';

describe('dueDeadlineMs (HS2-SV5CM3)', () => {
  it('ends a due date at the last millisecond of that day in the project zone', () => {
    expect(dueDeadlineMs('2026-12-01', 'UTC')).toBe(Date.parse('2026-12-02T00:00:00Z') - 1);
    // Los Angeles is UTC-8 in December, so the day ends at 08:00 UTC the next day.
    expect(dueDeadlineMs('2026-12-01', 'America/Los_Angeles')).toBe(Date.parse('2026-12-02T08:00:00Z') - 1);
    expect(dueDeadlineMs('2026-12-01', 'Asia/Kolkata')).toBe(Date.parse('2026-12-01T18:30:00Z') - 1);
  });

  it('follows daylight-saving transitions and reads an unknown zone as UTC', () => {
    // 2026-03-08 is the US spring-forward day; the next day starts at UTC-7.
    expect(dueDeadlineMs('2026-03-08', 'America/Los_Angeles')).toBe(Date.parse('2026-03-09T07:00:00Z') - 1);
    expect(dueDeadlineMs('2026-12-31', 'Not/AZone')).toBe(Date.parse('2027-01-01T00:00:00Z') - 1);
  });

  it('rejects values that are not real calendar dates', () => {
    expect(dueDeadlineMs('2026-02-30', 'UTC')).toBeUndefined();
    expect(dueDeadlineMs('next week', 'UTC')).toBeUndefined();
    expect(dueDeadlineMs('2026-1-1', 'UTC')).toBeUndefined();
  });
});
