import { describe, expect, it, vi } from 'vitest';

import { defined } from './test-defined';
import { completionDayStarts, ticketCompletionTrend } from './ticket-completion-trend';

function localTimestamp(day: number, hour = 12): string {
  return new Date(2026, 8, day, hour).toISOString();
}

describe('ticket completion trend', () => {
  it('counts the last seven local calendar days from oldest through today', () => {
    const trend = ticketCompletionTrend(
      [
        { completed_at: localTimestamp(1) },
        { completed_at: localTimestamp(3) },
        { completed_at: localTimestamp(3, 18) },
        { completed_at: localTimestamp(7) },
        { completed_at: localTimestamp(8) },
        { completed_at: 'not-a-date' },
        {},
      ],
      new Date(2026, 8, 7, 20),
    );

    expect(trend).toEqual([1, 0, 2, 0, 0, 0, 1]);
  });

  it('supports explicit window sizes without manufacturing days', () => {
    expect(ticketCompletionTrend([{ completed_at: localTimestamp(7) }], new Date(2026, 8, 7), 1)).toEqual([1]);
    expect(ticketCompletionTrend([], new Date(2026, 8, 7), 0)).toEqual([]);
  });

  it('provides eight local-midnight boundaries for an exact seven-day server summary', () => {
    const starts = completionDayStarts(new Date(2026, 8, 7, 20));
    expect(starts).toHaveLength(8);
    expect(starts.map((value) => new Date(value).getDate())).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
    expect(starts.every((value) => new Date(value).getHours() === 0)).toBe(true);
  });

  it.each([
    {
      transition: 'spring forward',
      now: '2026-03-09T19:00:00.000Z',
      starts: [
        '2026-03-03T08:00:00.000Z',
        '2026-03-04T08:00:00.000Z',
        '2026-03-05T08:00:00.000Z',
        '2026-03-06T08:00:00.000Z',
        '2026-03-07T08:00:00.000Z',
        '2026-03-08T08:00:00.000Z',
        '2026-03-09T07:00:00.000Z',
        '2026-03-10T07:00:00.000Z',
      ],
    },
    {
      transition: 'fall back',
      now: '2026-11-02T20:00:00.000Z',
      starts: [
        '2026-10-27T07:00:00.000Z',
        '2026-10-28T07:00:00.000Z',
        '2026-10-29T07:00:00.000Z',
        '2026-10-30T07:00:00.000Z',
        '2026-10-31T07:00:00.000Z',
        '2026-11-01T07:00:00.000Z',
        '2026-11-02T08:00:00.000Z',
        '2026-11-03T08:00:00.000Z',
      ],
    },
  ])('keeps seven local calendar buckets through $transition', ({ now, starts }) => {
    vi.stubEnv('TZ', 'America/Los_Angeles');
    try {
      // Check the window edges and both midnights bounding the short or long day.
      const completions = [starts[0], starts[5], starts[6], starts[7]].flatMap((midnight) => [
        { completed_at: new Date(Date.parse(defined(midnight)) - 1).toISOString() },
        { completed_at: midnight },
      ]);
      expect({
        boundaries: completionDayStarts(new Date(now)),
        trend: ticketCompletionTrend(completions, new Date(now)),
      }).toEqual({ boundaries: starts, trend: [1, 0, 0, 0, 1, 2, 2] });
    } finally {
      vi.unstubAllEnvs();
    }
  });
});
