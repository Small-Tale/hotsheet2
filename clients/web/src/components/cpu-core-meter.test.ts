import { describe, expect, it } from 'vitest';

import { CPU_CORE_METER_SEGMENTS, CpuCoreMeter, cpuCoreMeterLayout, cpuCoreMeterLevel } from './cpu-core-meter';

const lit = (html: string) => (html.match(/data-lit="true"/gu) ?? []).length;

describe('HS2-CPFBWP CpuCoreMeter', () => {
  it('lights one segment per started fifth, none when idle', () => {
    expect([0, 0.1, 20, 20.1, 59, 80, 80.1, 100, 140, Number.NaN].map(cpuCoreMeterLevel)).toEqual([
      0, 1, 1, 2, 3, 4, 5, 5, 5, 0,
    ]);
  });

  it('draws one column per core with the peak segment marked, values in its name', () => {
    const html = String(CpuCoreMeter({ cores: [100, 0, 41] }));
    expect(html).toContain('data-cores="3"');
    expect((html.match(/<rect/gu) ?? []).length).toBe(3 * CPU_CORE_METER_SEGMENTS);
    expect(lit(html)).toBe(5 + 0 + 3);
    expect(html).toContain('aria-label="3 cores: core 1 100%, core 2 0%, core 3 41%"');
    expect(html).toContain('--_cpu-core-meter-width: 1.375rem');
    // An empty list still renders a valid, empty meter.
    expect(String(CpuCoreMeter({ cores: [] }))).toContain('data-cores="0"');
  });

  it('keeps its natural width by default and spans its container when asked (HS2-MKCJZN)', () => {
    const natural = String(CpuCoreMeter({ cores: [10, 20, 30] }));
    expect(natural).toContain('data-width="natural"');
    const fill = String(CpuCoreMeter({ cores: [10, 20, 30], width: 'fill' }));
    expect(fill).toContain('data-width="fill"');
    expect(fill).toContain('data-cores="3"');
  });
});

describe('HS2-MS8V19 core kinds (option B: width and cluster gap)', () => {
  const xs = (html: string) => [...html.matchAll(/ x="([\d.]+)"/gu)].map((match) => Number(match[1]));
  const widths = (html: string) => [...html.matchAll(/ width="([\d.]+)"/gu)].map((match) => Number(match[1]));

  it('narrows standard and efficiency columns and widens the gap where the kind changes', () => {
    const { columns, width } = cpuCoreMeterLayout(5, [
      'efficiency',
      'efficiency',
      'standard',
      'performance',
      'performance',
    ]);
    expect(columns).toEqual([
      { x: 0, width: 3 },
      { x: 5, width: 3 },
      { x: 14, width: 4.5 },
      { x: 24.5, width: 6 },
      { x: 32.5, width: 6 },
    ]);
    expect(width).toBe(38.5);
    // Without kinds the layout is exactly today's: 6-unit columns, 2-unit gaps.
    expect(cpuCoreMeterLayout(3)).toEqual({
      columns: [
        { x: 0, width: 6 },
        { x: 8, width: 6 },
        { x: 16, width: 6 },
      ],
      width: 22,
    });
  });

  it('names every core kind in the title and accessible name', () => {
    const html = String(CpuCoreMeter({ cores: [5, 91, 40], kinds: ['efficiency', 'performance', 'unknown'] }));
    expect(html).toContain('data-core-kinds="true"');
    expect(html).toContain(
      'aria-label="3 cores (1 performance, 1 efficiency, 1 unknown): core 1 (efficiency) 5%, core 2 (performance) 91%, core 3 40%"',
    );
    expect((html.match(/data-kind="efficiency"/gu) ?? []).length).toBe(CPU_CORE_METER_SEGMENTS);
  });

  it('renders exactly as before with no, mismatched or all-unknown kinds', () => {
    const plain = String(CpuCoreMeter({ cores: [10, 20] }));
    for (const kinds of [undefined, [], ['performance'], ['unknown', 'unknown']] as const) {
      const html = String(CpuCoreMeter({ cores: [10, 20], kinds }));
      expect(html).toBe(plain);
      expect(html).not.toContain('data-kind');
      expect(xs(html)).toEqual([...Array<number>(CPU_CORE_METER_SEGMENTS).fill(0), ...Array<number>(5).fill(8)]);
      expect(new Set(widths(html))).toEqual(new Set([6]));
    }
  });
});

describe('HS2-A7E4H1 pending CpuCoreMeter', () => {
  it('draws every column unlit in the host layout and says it is waiting, never a value', () => {
    const html = String(
      CpuCoreMeter({
        cores: [0, 0, 0],
        kinds: ['performance', 'efficiency', 'efficiency'],
        width: 'fill',
        pending: true,
      }),
    );
    expect(html).toContain('data-pending="true"');
    expect(html).toContain('data-cores="3"');
    expect(html).toContain('data-core-kinds="true"');
    expect(html).toContain('data-width="fill"');
    expect(lit(html)).toBe(0);
    expect(html).toContain('aria-label="3 cores: waiting for a reading"');
    expect(html).not.toContain('0%');
    // Pending ignores any values it is handed; a live meter carries no pending marker.
    expect(lit(String(CpuCoreMeter({ cores: [100, 100], pending: true })))).toBe(0);
    expect(String(CpuCoreMeter({ cores: [100, 100] }))).not.toContain('data-pending');
  });
});
