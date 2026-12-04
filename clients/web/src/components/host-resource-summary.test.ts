import { describe, expect, it } from 'vitest';

import { hostGaugeDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { HostResourceSummary } from './host-resource-summary';

describe('Compact availability (HS2-7TCXXW)', () => {
  it('keeps the full metric name and explicit readings when neighboring data is missing', () => {
    const readings = { ...hostGaugeDemoReadings, cpu: { status: 'unavailable' as const } };
    for (const layout of ['compact', 'page'] as const) {
      const markup = String(HostResourceSummary({ readings, layout }));
      expect(markup).toContain(`data-host-resource-summary="${layout}"`);
      expect(markup).toContain('aria-label="CPU: Unavailable"');
      expect(markup).toContain('aria-label="GPU: 0%"');
      expect(markup).toContain('aria-label="RAM: 66%"');
      expect(markup).toContain('aria-label="AI: Unavailable"');
      expect(markup).toContain('class="host-resource-summary__unavailable-full">Unavailable</span>');
      expect(markup).toMatch(/title="Unavailable" aria-hidden="true">\s*N\/A\s*<\/span>/);
    }
  });
});

describe('HostResourceSummary (HS2-JS0ZQW)', () => {
  it('uses real CPU, GPU, RAM, and per-minute AI readings without ticket gauges', () => {
    const markup = String(
      HostResourceSummary({
        readings: hostGaugeDemoReadings,
        summary: {
          state: 'active',
          activity: 'active',
          tokensPerMinute: 1600,
          tokensPeakPerMinute: 6200,
          tokenTrend: [200, 400, 800, 1200, 1400, 1600],
          ticketsUpdatedPerHour: 14,
          ticketsPeakPerHour: 22,
          workersLive: 2,
          workersExpected: 2,
          waiting: 0,
          overrunCount: 0,
          ci: { status: 'unavailable', branch: 'main' },
          ciRuns: [],
        },
      }),
    );
    expect(markup).toContain('CPU: 42%');
    expect(markup).toContain('GPU: 0%');
    expect(markup).toContain('RAM: 66%');
    expect(markup).toContain('AI: 1600 tok/min');
    expect(markup).toContain('AI usage over the last 6 minutes: 200, 400, 800, 1200, 1400, 1600');
    expect(markup).not.toContain('tickets/hour');
  });
});
