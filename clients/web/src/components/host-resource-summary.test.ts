import { describe, expect, it } from 'vitest';

import { hostGaugeDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { HostResourceSummary } from './host-resource-summary';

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

  it('keeps the CPU aggregate and selects cores or history only on the Host Stats page (HS2-4X4GH8)', () => {
    const readings = { ...hostGaugeDemoReadings, cpuCores: [0, 100, 25, 50] };
    const page = String(HostResourceSummary({ readings, layout: 'page' }));
    expect(page).toContain('CPU: 42%');
    expect(page).toContain('4 cores: core 1 0%, core 2 100%, core 3 25%, core 4 50%');
    expect(page).not.toContain('Recent CPU usage, percent');
    const fallback = String(HostResourceSummary({ readings: hostGaugeDemoReadings, layout: 'page' }));
    expect(fallback).toContain('CPU: 42%');
    expect(fallback).toContain('Recent CPU usage, percent');
    expect(fallback).not.toContain('data-component="cpu-core-meter"');
    const compact = String(HostResourceSummary({ readings }));
    expect(compact).toContain('CPU: 42%');
    expect(compact).not.toContain('data-component="cpu-core-meter"');
    expect(compact).not.toContain('Recent CPU usage, percent');
  });
});
