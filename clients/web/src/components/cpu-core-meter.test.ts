import { describe, expect, it } from 'vitest';

import {
  CPU_CORE_METER_SEGMENTS,
  CpuCoreMeter,
  cpuCoreMeterLayout,
  cpuCoreMeterLevel,
  cpuCoreMeterOrder,
} from './cpu-core-meter';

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

  it('narrows lower tiers by rank and widens the gap where the tier changes (HS2-DZT1E2)', () => {
    const { columns, width } = cpuCoreMeterLayout(5, [
      'performance',
      'performance',
      'standard',
      'efficiency',
      'efficiency',
    ]);
    expect(columns).toEqual([
      { x: 0, width: 6 },
      { x: 8, width: 6 },
      { x: 20, width: 4.5 },
      { x: 30.5, width: 3 },
      { x: 35.5, width: 3 },
    ]);
    expect(width).toBe(38.5);
    // Width follows the tier's rank among the tiers present, not its name: a P/E chip's efficiency tier and an
    // M5 Pro's standard (Performance) tier are both the second tier.
    expect(cpuCoreMeterLayout(2, ['performance', 'efficiency']).columns).toEqual([
      { x: 0, width: 6 },
      { x: 12, width: 4.5 },
    ]);
    expect(cpuCoreMeterLayout(2, ['performance', 'standard']).columns).toEqual([
      { x: 0, width: 6 },
      { x: 12, width: 4.5 },
    ]);
    // A single known tier draws full width; an unknown core always draws full width.
    expect(cpuCoreMeterLayout(2, ['efficiency', 'unknown']).columns).toEqual([
      { x: 0, width: 6 },
      { x: 12, width: 6 },
    ]);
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

  it('names every core kind in the title and accessible name, highest tier first (HS2-DZT1E2)', () => {
    const html = String(CpuCoreMeter({ cores: [5, 91, 40], kinds: ['efficiency', 'performance', 'unknown'] }));
    expect(html).toContain('data-core-kinds="true"');
    expect(html).toContain(
      'aria-label="3 cores (1 performance, 1 efficiency, 1 unknown): core 1 (performance) 91%, core 2 (efficiency) 5%, core 3 40%"',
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

describe('HS2-DZT1E2 OS tier names and highest-tier-first order', () => {
  const kindsInOrder = (html: string) =>
    [...html.matchAll(/data-kind="(\w+)"/gu)].map((match) => match[1]).filter((_, index) => index % 5 === 0);
  /** The M5 Pro's shape: 10 `M` (Performance) cores on the low logical ids, then 5 `P` (Super) cores. */
  const M5_PRO_KINDS = [...Array(10).fill('standard'), ...Array(5).fill('performance')] as (
    'standard' | 'performance'
  )[];
  const M5_PRO_CORES = [10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 90, 91, 92, 93, 94];
  const M5_PRO_NAMES = { performance: 'Super', standard: 'Performance' };

  it('orders cores by tier, keeping OS order within a tier', () => {
    expect(cpuCoreMeterOrder(5, ['efficiency', 'standard', 'performance', 'efficiency', 'performance'])).toEqual([
      2, 4, 1, 0, 3,
    ]);
    expect(cpuCoreMeterOrder(3, ['unknown', 'efficiency', 'unknown'])).toEqual([1, 0, 2]);
    expect(cpuCoreMeterOrder(3)).toEqual([0, 1, 2]);
  });

  it('draws the M5 Pro Super cores first and names both tiers from the OS', () => {
    const html = String(CpuCoreMeter({ cores: M5_PRO_CORES, kinds: M5_PRO_KINDS, kindNames: M5_PRO_NAMES }));
    expect(kindsInOrder(html)).toEqual([...Array(5).fill('performance'), ...Array(10).fill('standard')]);
    expect(html).toContain(
      'aria-label="15 cores (5 Super, 10 Performance): core 1 (Super) 90%, core 2 (Super) 91%, core 3 (Super) 92%, core 4 (Super) 93%, core 5 (Super) 94%, core 6 (Performance) 10%,',
    );
    expect(html).not.toContain('standard)');
    expect(html).not.toContain('efficiency');
    // The busiest (Super) cores are lit in the first five columns.
    const firstColumnLit = (html.match(/<rect[^>]*>/gu) ?? [])
      .slice(0, 5)
      .filter((rect) => rect.includes('data-lit="true"'));
    expect(firstColumnLit).toHaveLength(5);
  });

  it('keeps the generic label for any kind the OS does not name, and without names', () => {
    const partial = String(
      CpuCoreMeter({
        cores: [1, 2],
        kinds: ['efficiency', 'performance'],
        kindNames: { performance: 'Super', efficiency: ' ' },
      }),
    );
    expect(partial).toContain(
      'aria-label="2 cores (1 Super, 1 efficiency): core 1 (Super) 2%, core 2 (efficiency) 1%"',
    );
    const generic = String(CpuCoreMeter({ cores: M5_PRO_CORES, kinds: M5_PRO_KINDS }));
    expect(generic).toContain('(5 performance, 10 standard)');
    // Names without usable kinds change nothing.
    expect(String(CpuCoreMeter({ cores: [10, 20], kindNames: M5_PRO_NAMES }))).toBe(
      String(CpuCoreMeter({ cores: [10, 20] })),
    );
  });

  it('keeps the pending meter in the tier layout without values', () => {
    const html = String(
      CpuCoreMeter({ cores: M5_PRO_CORES.map(() => 0), kinds: M5_PRO_KINDS, kindNames: M5_PRO_NAMES, pending: true }),
    );
    expect(kindsInOrder(html).slice(0, 5)).toEqual(Array(5).fill('performance'));
    expect(html).toContain('aria-label="15 cores: waiting for a reading"');
  });
});
