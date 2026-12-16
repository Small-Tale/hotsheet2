import { describe, expect, it } from 'vitest';

import type { PhaseReport as PhaseReportData } from '../api';
import { parsePhaseReport } from '../server-response-parsers';
import { formatPhaseDuration, PhaseReport, phaseReportQuery } from './phase-report';

const MINUTE = 60_000;
const report: PhaseReportData = {
  completed_tickets: 3,
  tickets_with_phases: 2,
  phases: [
    {
      phase: 'working',
      label: 'Working',
      tickets: 2,
      wall: { median_ms: 45_000, p75_ms: 12.5 * MINUTE, p90_ms: 192 * MINUTE, total_ms: 0 },
      active: { median_ms: 30_000, p75_ms: 2 * MINUTE, p90_ms: 90 * MINUTE, total_ms: 0 },
    },
  ],
};

describe('HS2-QYXMM7 phase report panel', () => {
  it('formats durations like the CLI', () => {
    expect(formatPhaseDuration(0)).toBe('0s');
    expect(formatPhaseDuration(45_000)).toBe('45s');
    expect(formatPhaseDuration(59_499)).toBe('59s');
    expect(formatPhaseDuration(60_000)).toBe('1.0m');
    expect(formatPhaseDuration(12.5 * MINUTE)).toBe('12.5m');
    expect(formatPhaseDuration(192 * MINUTE)).toBe('3.2h');
  });

  it('maps an inclusive day range to since and an exclusive next-day until', () => {
    expect(phaseReportQuery({})).toEqual({});
    expect(phaseReportQuery({ from: '2026-12-01' })).toEqual({ since: '2026-12-01' });
    expect(phaseReportQuery({ to: '2026-12-31' })).toEqual({ until: '2027-01-01' });
    expect(phaseReportQuery({ from: '2028-02-28', to: '2028-02-28' })).toEqual({
      since: '2028-02-28',
      until: '2028-02-29',
    });
    // A malformed or impossible day is dropped rather than sent.
    expect(phaseReportQuery({ from: '12/01', to: '2026-13-45' })).toEqual({});
  });

  it('parses the server report and refuses a malformed row', () => {
    expect(parsePhaseReport({ ...report, since: '2026-12-01T00:00:00Z', tickets: [] })).toMatchObject(report);
    expect(() => parsePhaseReport({ ...report, phases: [{ phase: 'working' }] })).toThrow(/phase report/);
    expect(() => parsePhaseReport({ ...report, since: null })).toThrow(/phase report/);
  });

  it('renders each phase with wall and active percentiles under the range fields', () => {
    const markup = String(
      PhaseReport({ state: { range: { from: '2026-12-01', to: '2026-12-15' }, status: 'ready', report } }),
    );
    expect(markup).toContain('data-state="ready"');
    expect(markup).toContain('3 completed tickets, 2 with phase history.');
    expect(markup).toMatch(/data-action="set-phase-report-range"/);
    expect(markup).toMatch(/name="from"[^>]*value="2026-12-01"|value="2026-12-01"[^>]*name="from"/);
    expect(markup).toMatch(/name="to"[^>]*value="2026-12-15"|value="2026-12-15"[^>]*name="to"/);
    const row = /<tr data-phase="working"[\s\S]*?<\/tr>/.exec(markup)?.[0] ?? '';
    expect([...row.matchAll(/<td>([^<]*)<\/td>/g)].map((match) => match[1])).toEqual([
      '2',
      '45s',
      '12.5m',
      '3.2h',
      '30s',
      '2.0m',
      '1.5h',
    ]);
  });

  it('keeps the range fields in the loading, error and empty states', () => {
    const range = { from: '2026-12-01' };
    const loading = String(PhaseReport({ state: { range, status: 'loading' } })),
      error = String(PhaseReport({ state: { range, status: 'error', message: 'since: bad day' } })),
      none = String(
        PhaseReport({ state: { range, status: 'ready', report: { ...report, completed_tickets: 0, phases: [] } } }),
      ),
      unphased = String(PhaseReport({ state: { range, status: 'ready', report: { ...report, phases: [] } } }));
    for (const markup of [loading, error, none, unphased])
      expect(markup).toContain('data-action="set-phase-report-range"');
    expect(loading).toContain('Loading Phase Durations');
    expect(error).toContain('Phase durations are unavailable.');
    expect(error).toContain('since: bad day');
    expect(none).toContain('Phase durations appear once tickets in this range are completed.');
    expect(unphased).toContain('No completed ticket in this range recorded a started phase.');
    for (const markup of [loading, error, none, unphased]) expect(markup).not.toContain('<table');
  });
});
