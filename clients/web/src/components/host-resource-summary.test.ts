import { describe, expect, it } from 'vitest';

import { projectLiveSummary } from '../project-live-summary';
import { hostGaugeDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { demoLiveState } from '../ux-demo/live-section-fixtures';
import { glanceSparklinePoints } from './glance-sparkline';
import { compactRate, HostResourceSummary, singleGpuName } from './host-resource-summary';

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
          tokenSeries: { bucketMs: 10_000, buckets: [] },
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
    expect(markup).toContain('AI: 1600 fresh tok/min');
    expect(markup).toContain('AI usage over the last 6 minutes: 200, 400, 800, 1200, 1400, 1600');
    expect(markup).not.toContain('tickets/hour');
  });

  it('HS2-RV6YTR slides the AI line on the gauges tick and keeps its label and rate stable', () => {
    const minute = 60_000,
      start = Date.UTC(2026, 11, 9, 10, 0, 0),
      summary = {
        ...projectLiveSummary([demoLiveState('quiet')], start + 20_000)!,
        tokenSeries: {
          bucketMs: minute,
          buckets: [0, 1, 2, 3, 4, 5, 6].map((index) => ({
            startMs: start - (6 - index) * minute,
            tokens: (index + 1) * 100,
          })),
        },
      };
    const render = (nowMs?: number) =>
      String(
        HostResourceSummary({
          readings: { ...hostGaugeDemoReadings, ...(nowMs === undefined ? {} : { nowMs }) },
          summary,
        }),
      );
    const polyline = (markup: string) => /<polyline points="([^"]+)"/u.exec(markup)![1];
    const label = (markup: string) => /aria-label="(AI usage over[^"]+)"/u.exec(markup)![1];
    const first = render(start + 20_000),
      second = render(start + 22_000);
    expect(polyline(first)).not.toBe(polyline(second));
    // The line starts at the left edge and ends at the newest complete minute, the one that ended at
    // `start`: 22 s of a 360 s, 120-unit window short of the right edge (HS2-2W0XBE).
    expect(polyline(second)?.split(' ')[0]).toMatch(/^0,/u);
    expect(polyline(second)?.split(' ').at(-1)).toMatch(/^112\.67,/u);
    expect(label(first)).toBe(label(second));
    expect(first.match(/aria-label="AI: [^"]+"/u)![0]).toBe(second.match(/aria-label="AI: [^"]+"/u)![0]);
    // Without a tick time (a static demo), the whole minutes are spaced evenly as before.
    expect(polyline(render())).toBe(glanceSparklinePoints(summary.tokenTrend));
  });

  it('keeps the CPU aggregate and selects cores or history only on the Host Stats page (HS2-4X4GH8)', () => {
    const readings = { ...hostGaugeDemoReadings, cpuCores: [0, 100, 25, 50] };
    const page = String(HostResourceSummary({ readings, layout: 'page' }));
    expect(page).toContain('CPU: 42%');
    expect(page).toContain('4 cores: core 1 0%, core 2 100%, core 3 25%, core 4 50%');
    // The full-width core meter leads the box, before the CPU percentage (HS2-MKCJZN).
    expect(page).toContain('data-width="fill"');
    expect(page.indexOf('data-component="cpu-core-meter"')).toBeLessThan(page.indexOf('CPU: 42%'));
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

describe('HS2-GM2JXQ compact AI rate', () => {
  it('scales the rate with K, M, B and T suffixes at three significant digits', () => {
    expect(
      [0, 0.4, 999, 1600, 141075, 697742, 999_950, 2_400_000, 3_250_000_000, 1_200_000_000_000, 4.5e15].map(
        compactRate,
      ),
    ).toEqual(['0', '0', '999', '1.6K', '141K', '698K', '1M', '2.4M', '3.25B', '1.2T', '4500T']);
  });

  it('shows the scaled value over its unit and keeps the exact rate in the accessible name', () => {
    const summary = {
      state: 'active' as const,
      activity: 'active' as const,
      tokensPerMinute: 141075,
      tokensPeakPerMinute: 200000,
      tokenTrend: [100000, 141075],
      tokenSeries: { bucketMs: 10_000, buckets: [] },
      ticketsUpdatedPerHour: 0,
      ticketsPeakPerHour: 0,
      workersLive: 1,
      workersExpected: 1,
      waiting: 0,
      overrunCount: 0,
      ci: { status: 'unavailable' as const, branch: 'main' },
      ciRuns: [],
    };
    for (const layout of ['compact', 'page'] as const) {
      const markup = String(HostResourceSummary({ readings: hostGaugeDemoReadings, summary, layout }));
      expect(markup).toContain('aria-label="AI: 141075 fresh tok/min"');
      expect(markup).toMatch(/data-ai-rate-value=""[^>]*>141K</);
      expect(markup).toMatch(/>\s*tok\/min\s*</);
      expect(markup).not.toContain('141075 tok/min<');
    }
    const unavailable = String(HostResourceSummary({ readings: hostGaugeDemoReadings }));
    expect(unavailable).toContain('aria-label="AI: Unavailable"');
    expect(unavailable).not.toContain('data-ai-rate-value');
  });
});

describe('GPU model name (HS2-AYR4RY)', () => {
  const withGpus = (names: string[]) => ({
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware!.map((row) =>
      row.kind === 'gpu'
        ? {
            ...row,
            devices: names.map((name, index) => ({
              id: `gpu-${index}`,
              name,
              readings: [{ label: 'Activity', value: '25%', raw: 25 }],
            })),
          }
        : row,
    ),
  });

  it('names the only GPU on its gauge and never the numbered fallback', () => {
    expect(singleGpuName(withGpus(['Apple M5 Pro']))).toBe('Apple M5 Pro');
    expect(singleGpuName(withGpus(['GPU 1']))).toBeUndefined();
    expect(singleGpuName(withGpus([]))).toBeUndefined();
    expect(singleGpuName(withGpus(['Apple M5 Pro', 'AMD Radeon Pro W6800X']))).toBeUndefined();
    expect(singleGpuName({ ...hostGaugeDemoReadings, hardware: undefined })).toBeUndefined();
    for (const layout of ['compact', 'page'] as const) {
      const named = String(HostResourceSummary({ readings: withGpus(['Apple M5 Pro']), layout }));
      expect(named).toContain('aria-label="GPU: 0%" title="Apple M5 Pro"');
      expect(named).toContain('Apple M5 Pro GPU utilization');
      const plain = String(HostResourceSummary({ readings: withGpus(['GPU 1']), layout }));
      expect(plain).not.toMatch(/aria-label="GPU: [^"]*" title=/);
      expect(plain).toContain('"GPU utilization"');
    }
  });
});

describe('RAM total label (HS2-NX41K9)', () => {
  it('names the total memory on Host Stats, keeps the compact quarter-width label short', () => {
    const readings = hostGaugeDemoReadings;
    expect(readings.memoryTotalBytes).toBe(32 * 1024 ** 3);
    const page = String(HostResourceSummary({ readings, layout: 'page' }));
    expect(page).toMatch(/aria-label="RAM: 66%"[^]*?>\s*RAM \(32 GB\)\s*</);
    const compact = String(HostResourceSummary({ readings, layout: 'compact' }));
    expect(compact).not.toContain('RAM (32 GB)');
    expect(compact).toMatch(/aria-label="RAM: 66%"[^]*?>\s*RAM\s*</);
    const withoutTotal = { ...hostGaugeDemoReadings };
    delete withoutTotal.memoryTotalBytes;
    const unknown = String(HostResourceSummary({ readings: withoutTotal, layout: 'page' }));
    expect(unknown).toMatch(/aria-label="RAM: 66%"[^]*?>\s*RAM\s*</);
    const small = String(
      HostResourceSummary({ readings: { ...readings, memoryTotalBytes: 8 * 1024 ** 3 }, layout: 'page' }),
    );
    expect(small).toContain('RAM (8 GB)');
  });
});

describe('CPU core count label (HS2-D2TY03)', () => {
  it('names the core count on Host Stats in the RAM label format and keeps the compact label short', () => {
    const readings = { ...hostGaugeDemoReadings, cpuCoreCount: 10 };
    const page = String(HostResourceSummary({ readings, layout: 'page' }));
    expect(page).toMatch(/aria-label="CPU: 42%"[^]*?>\s*CPU \(10 core\)\s*</);
    const compact = String(HostResourceSummary({ readings, layout: 'compact' }));
    expect(compact).not.toContain('CPU (10 core)');
    expect(compact).toMatch(/aria-label="CPU: 42%"[^]*?>\s*CPU\s*</);
    const unknown = String(HostResourceSummary({ readings: hostGaugeDemoReadings, layout: 'page' }));
    expect(unknown).toMatch(/aria-label="CPU: 42%"[^]*?>\s*CPU\s*</);
  });
});

describe('HS2-A7E4H1 Host Stats CPU while a switched host warms up', () => {
  const trendOnly = { ...hostGaugeDemoReadings, cpuCores: undefined };

  it('holds the full-width meter in the host layout instead of the history chart', () => {
    const readings = {
      ...trendOnly,
      cpuCoresPending: { count: 4, kinds: ['performance', 'performance', 'efficiency', 'efficiency'] as const },
    };
    const page = String(HostResourceSummary({ readings, layout: 'page' }));
    expect(page).toContain('data-pending="true"');
    expect(page).toContain('data-cores="4"');
    expect(page).toContain('data-width="fill"');
    expect(page).toContain('4 cores: waiting for a reading');
    expect(page).not.toContain('Recent CPU usage, percent');
    expect(page.indexOf('data-component="cpu-core-meter"')).toBeLessThan(page.indexOf('CPU: 42%'));
  });

  it('holds the meter height with a labeled skeleton before any frame names the cores', () => {
    const page = String(HostResourceSummary({ readings: { ...trendOnly, cpuCoresPending: {} }, layout: 'page' }));
    expect(page).toContain('data-cpu-core-placeholder');
    expect(page).toContain('Per-core CPU meter: waiting for a reading');
    expect(page).not.toContain('data-component="cpu-core-meter"');
    expect(page).not.toContain('Recent CPU usage, percent');
  });

  it('shows live cores over a pending flag, keeps the history fallback without one, and leaves compact alone', () => {
    const live = String(
      HostResourceSummary({
        readings: { ...hostGaugeDemoReadings, cpuCores: [10, 90], cpuCoresPending: { count: 2 } },
        layout: 'page',
      }),
    );
    expect(live).toContain('2 cores: core 1 10%, core 2 90%');
    expect(live).not.toContain('data-pending');
    expect(String(HostResourceSummary({ readings: trendOnly, layout: 'page' }))).toContain('Recent CPU usage, percent');
    const compact = String(HostResourceSummary({ readings: { ...trendOnly, cpuCoresPending: { count: 4 } } }));
    expect(compact).not.toContain('data-component="cpu-core-meter"');
    expect(compact).not.toContain('data-cpu-core-placeholder');
  });
});

describe('Stable compact readout (HS2-JEFJAC, HS2-X4CCDQ)', () => {
  it('keeps the same four cells and non-wrapping text slots as live CPU moves from 8% to 100%', () => {
    const shapes = [8, 88, 100].map((percent) => {
      const markup = String(
        HostResourceSummary({
          readings: { ...hostGaugeDemoReadings, cpu: { status: 'live', percent, valueText: `${percent}%` } },
        }),
      );
      expect(markup).toContain(`aria-label="CPU: ${percent}%"`);
      // Every text slot in the compact readout holds one line, so a longer value never reflows its neighbors.
      expect(markup).toContain('data-wrap="nowrap"');
      expect(markup).not.toMatch(/data-wrap="(?!nowrap)/);
      return {
        columns: /data-columns="(\d+)"/.exec(markup)?.[1],
        cells: [...markup.matchAll(/<section class="([^"]+)" aria-label="(\w+):/g)].map(
          ([, owner, label]) => `${owner}:${label}`,
        ),
      };
    });
    expect(shapes[0]).toEqual({
      columns: '4',
      cells: [
        'host-resource-dial:CPU',
        'host-resource-dial:GPU',
        'host-resource-summary__metric:RAM',
        'host-resource-summary__metric:AI',
      ],
    });
    expect(shapes[1]).toEqual(shapes[0]);
    expect(shapes[2]).toEqual(shapes[0]);
  });
});
