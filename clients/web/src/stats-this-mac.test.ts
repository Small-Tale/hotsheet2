import { describe, expect, it } from 'vitest';

import { parseHostHealth } from './host-health';
import { cpuTrend, diskGrowthLines, formatBytes, hostPlatform, thisMacCards } from './stats-this-mac';
import {
  diskGrowthFixture,
  hostHealthFixture,
  LONG_PROCESS_NAME,
  LONG_WORKTREE_LABEL,
} from './ux-demo/host-health-fixtures';

const card = (scenario: Parameters<typeof hostHealthFixture>[0], id: string) =>
  thisMacCards(hostHealthFixture(scenario)).find((item) => item.id === id);

describe('HS2-NS0AYR This Mac cards', () => {
  it('fixtures match the server contract', () => {
    for (const scenario of [
      'normal',
      'crossed',
      'unsupported',
      'disks',
      'long-process',
      'growth-measured',
      'growth-partial',
      'growth-none',
    ] as const)
      expect(() => parseHostHealth(hostHealthFixture(scenario))).not.toThrow();
  });

  it('shows disk, memory, CPU, and power when normal; network and thermal stay hidden', () => {
    const cards = thisMacCards(hostHealthFixture('normal'));
    expect(cards.map((item) => item.id)).toEqual(['disk', 'memory', 'cpu', 'power']);
    expect(cards.every((item) => item.status === 'normal')).toBe(true);
    expect(card('normal', 'disk')).toMatchObject({ headline: '212 GB free', details: ['steady', 'of 494 GB'] });
    expect(card('normal', 'memory')).toMatchObject({ headline: 'Normal', details: ['swap 1.2 GB · steady'] });
    expect(card('normal', 'cpu')).toMatchObject({ headline: '34%', details: ['top: cargo (88%)'] });
    expect(card('normal', 'power')).toMatchObject({
      headline: 'Kept awake',
      details: ['on AC · lid open · sleep assertion held'],
    });
  });

  it('carries crossed thresholds with rate, projection, and the degraded network', () => {
    const cards = thisMacCards(hostHealthFixture('crossed'));
    expect(cards.map((item) => [item.id, item.status])).toEqual([
      ['disk', 'warning'],
      ['memory', 'normal'],
      ['cpu', 'warning'],
      ['power', 'normal'],
      ['network', 'critical'],
    ]);
    expect(card('crossed', 'disk')).toMatchObject({
      headline: '18 GB free',
      details: ['−2.1 GB/h · full in ~8h 36m', 'of 494 GB'],
    });
    expect(card('crossed', 'cpu')?.details).toEqual(['top: cargo (410%)', 'busy for 16m']);
    expect(card('crossed', 'network')).toMatchObject({ headline: 'No network route', details: [] });
  });

  it('shows thermal only while throttled', () => {
    const snapshot = hostHealthFixture('normal');
    snapshot.signals.thermal = {
      status: 'warning',
      reason: 'throttled',
      since: null,
      throttled: true,
      cpu_speed_limit: 70,
    };
    expect(thisMacCards(snapshot).at(-1)).toMatchObject({
      id: 'thermal',
      headline: 'Throttled',
      details: ['CPU speed limit 70%'],
    });
  });

  it('says unsupported or unavailable and never shows a value', () => {
    const cards = thisMacCards(hostHealthFixture('unsupported'));
    expect(cards.map((item) => [item.id, item.status, item.headline])).toEqual([
      ['disk', 'unsupported', 'Not supported'],
      ['memory', 'unsupported', 'Not supported'],
      ['cpu', 'unsupported', 'Not supported'],
      ['power', 'unavailable', 'Unavailable'],
    ]);
    expect(cards.flatMap((item) => item.details).join(' ')).not.toMatch(/\d/u);
  });

  it.each([
    [{ on_battery: true, battery_percent: 54, lid_closed: false, sleep_prevented: false }, 'On battery · 54%'],
    [{ on_battery: true, battery_percent: 12, lid_closed: true }, 'Lid closed on battery'],
    [{ on_battery: false, sleep_prevented: false, reason: 'idle_sleep_allowed' }, 'May sleep when idle'],
    [{ on_battery: false, sleep_prevented: false, idle_sleep_minutes: 0 }, 'On power'],
    [{ on_battery: null, sleep_prevented: null, lid_closed: null }, 'Unknown'],
  ])('names the power state %j as %s', (power, headline) => {
    const snapshot = hostHealthFixture('normal');
    snapshot.signals.power = { ...snapshot.signals.power, ...power };
    expect(thisMacCards(snapshot)[3]?.headline).toBe(headline);
  });

  it('formats bytes and the host platform', () => {
    expect(formatBytes(512 * 1024 ** 2)).toBe('512 MB');
    expect(formatBytes(1.25 * 1024 ** 2)).toBe('1.3 MB');
    expect(formatBytes(3 * 1024 ** 3)).toBe('3 GB');
    expect(hostPlatform(hostHealthFixture('normal'))).toBe('macOS · aarch64');
    expect(hostPlatform(hostHealthFixture('unsupported'))).toBe('Windows · x86_64');
  });

  it('HS2-RBFR94 draws the CPU hour from the first sample, naming gaps, and nothing without two samples', () => {
    expect(card('normal', 'cpu')?.trend).toEqual({
      values: [12, 18, 9, 22, 41, 37, 28, 31, 34],
      label: 'CPU busy percent, 5-minute averages over the last 45m',
    });
    const history = (average_percent: (number | null)[]) => ({ bucket_seconds: 300, ends_at: null, average_percent });
    expect(cpuTrend(history([null, 10, null, 30.4]))).toEqual({
      values: [10, 0, 30],
      label: 'CPU busy percent, 5-minute averages over the last 15m, 0 where the server took no sample',
    });
    expect(cpuTrend(undefined)).toBeUndefined();
    expect(cpuTrend(history([null, null]))).toBeUndefined();
    expect(cpuTrend(history([null, 40]))).toBeUndefined();
    // An unsupported or unavailable CPU card never shows a trend.
    expect(card('unsupported', 'cpu')?.trend).toBeUndefined();
  });

  it('HS2-2TEAFA marks the line naming the top process, keeping its CPU share whole', () => {
    expect(card('long-process', 'cpu')).toMatchObject({
      details: [`top: ${LONG_PROCESS_NAME} (97%)`],
      processLine: { index: 0, keep: ' (97%)'.length },
    });
    expect(card('crossed', 'cpu')?.processLine).toEqual({ index: 0, keep: ' (410%)'.length });
    // With the live core count first, the same line still holds the name.
    const live = {
      seq: 1,
      status: 'live' as const,
      sampled_at: null,
      busy_percent: 50,
      core_percent: [50, 50],
      interval_ms: 2000,
    };
    expect(thisMacCards(hostHealthFixture('long-process'), live)[2]).toMatchObject({
      details: [`2 cores · top: ${LONG_PROCESS_NAME} (97%)`],
      processLine: { index: 0, keep: 6 },
    });
    // A name without a share keeps no suffix; no name marks no line.
    const snapshot = hostHealthFixture('long-process');
    snapshot.signals.cpu = { ...snapshot.signals.cpu, top_process_percent: null };
    expect(thisMacCards(snapshot)[2]?.processLine).toEqual({ index: 0, keep: 0 });
    snapshot.signals.cpu = { ...snapshot.signals.cpu, top_process: null };
    expect(thisMacCards(snapshot)[2]?.processLine).toBeUndefined();
    expect(thisMacCards(snapshot, live)[2]?.processLine).toBeUndefined();
    expect(card('unsupported', 'cpu')?.processLine).toBeUndefined();
  });

  it('HS2-CPFBWP replaces the sampled CPU with a live frame and adds the core count and per-core values', () => {
    const live = {
      seq: 4,
      status: 'live' as const,
      sampled_at: '2026-11-06T10:47:02Z',
      busy_percent: 61.4,
      core_percent: [90, 32.8],
      interval_ms: 2000,
    };
    const snapshot = hostHealthFixture('normal');
    const cpu = thisMacCards(snapshot, live).find((item) => item.id === 'cpu');
    expect(cpu).toMatchObject({ headline: '61%', details: ['2 cores · top: cargo (88%)'], cores: [90, 32.8] });
    expect(cpu?.coreKinds).toBeUndefined();
    // HS2-MS8V19: matching core kinds travel with the cores.
    const kinded = { ...live, core_kind: ['performance' as const, 'efficiency' as const] };
    expect(thisMacCards(snapshot, kinded)[2]).toMatchObject({ coreKinds: ['performance', 'efficiency'] });
    expect(thisMacCards(snapshot, kinded)[2]?.coreKindNames).toBeUndefined();
    // HS2-DZT1E2: the OS's tier names travel with the kinds.
    const named = { ...kinded, core_kind_names: { performance: 'Super', efficiency: 'Efficiency' } };
    expect(thisMacCards(snapshot, named)[2]).toMatchObject({
      coreKinds: ['performance', 'efficiency'],
      coreKindNames: { performance: 'Super', efficiency: 'Efficiency' },
    });
    // Anything but a live frame leaves the sampled reading alone.
    for (const status of ['starting', 'unavailable', 'unsupported'] as const)
      expect(thisMacCards(snapshot, { ...live, status, busy_percent: null, core_percent: [] })[2]).toMatchObject({
        headline: '34%',
        details: ['top: cargo (88%)'],
      });
    expect(thisMacCards(snapshot, undefined)[2]?.cores).toBeUndefined();
    // A live frame shows even while the sampled CPU reader is unavailable.
    snapshot.signals.cpu = { ...snapshot.signals.cpu, status: 'unavailable', busy_percent: null, top_process: null };
    expect(thisMacCards(snapshot, live)[2]).toMatchObject({ headline: '61%', details: ['2 cores'] });
    expect(thisMacCards(snapshot)[2]?.headline).toBe('Unavailable');
  });

  it('HS2-NHK8V8 shows the store disk first, then each other monitored, connected disk with its own tint', () => {
    const cards = thisMacCards(hostHealthFixture('disks'));
    expect(cards.filter((item) => item.id === 'disk').map((item) => [item.key, item.title, item.status])).toEqual([
      ['disk', 'Disk', 'normal'],
      ['disk:uuid:0A1B2C3D-0000-4000-8000-000000000001', 'Disk · Backup', 'warning'],
    ]);
    // The store card reads the store's own volume, not the worst volume the signal names.
    expect(cards[0]).toMatchObject({ headline: '212 GB free' });
    expect(cards[1]).toMatchObject({ headline: '14 GB free', details: ['−1.5 GB/h · full in ~9h 18m', 'of 1863 GB'] });
    expect(new Set(cards.map((item) => item.key)).size).toBe(cards.length);
  });
});

describe('HS2-KK02QB largest growing directory', () => {
  it('names the largest grower on its own line, then its amount and window, on the store Disk card', () => {
    const disk = card('growth-measured', 'disk');
    expect(disk?.details).toEqual(['steady', 'of 494 GB', 'Grew most: worktrees/hs2-x', '+12 GB in 1h 00m']);
    expect(disk?.growthLine).toEqual({ index: 2, keep: 12 });
  });

  it('says a partial walk is partial and names only what it measured, truncating a long name', () => {
    const disk = card('growth-partial', 'disk');
    expect(disk?.details.slice(2)).toEqual([`Grew most: ${LONG_WORKTREE_LABEL}`, '+3.4 GB in 1h 00m · partial walk']);
    expect(disk?.growthLine).toEqual({ index: 2, keep: 12 });
  });

  it('distinguishes none yet, nothing grew, nothing found in a partial walk, and an older server', () => {
    expect(card('growth-none', 'disk')?.details.at(-1)).toBe('No growth measured yet');
    expect(card('growth-none', 'disk')?.growthLine).toBeUndefined();
    const measured = diskGrowthFixture('growth-measured')!;
    expect(diskGrowthLines({ ...measured, status: 'baseline', directory: null, grew_bytes: null })).toEqual({
      lines: ['No growth measured yet'],
    });
    expect(diskGrowthLines({ ...measured, directory: null, grew_bytes: null, since: null })?.lines).toEqual([
      'No Hot Sheet directory grew',
    ]);
    expect(diskGrowthLines({ ...measured, status: 'partial', directory: null, grew_bytes: null })?.lines).toEqual([
      'No growth found · partial walk',
    ]);
    expect(diskGrowthLines({ ...measured, since: null })?.lines).toEqual(['Grew most: worktrees/hs2-x', '+12 GB']);
    expect(diskGrowthLines({ ...measured, directory: 'data/x' })?.keep).toBe(6);
    // An older server sends no growth field: no line at all.
    expect(diskGrowthLines(undefined)).toBeUndefined();
    expect(card('normal', 'disk')?.details).toEqual(['steady', 'of 494 GB']);
    expect(card('normal', 'disk')?.growthLine).toBeUndefined();
  });

  it('shows growth only on the store Disk card, not on other monitored disks', () => {
    const base = hostHealthFixture('disks');
    const snapshot = {
      ...base,
      signals: { ...base.signals, disk: { ...base.signals.disk, growth: diskGrowthFixture('growth-measured') } },
    };
    const disks = thisMacCards(snapshot).filter((item) => item.id === 'disk');
    expect(disks[0]?.details).toContain('Grew most: worktrees/hs2-x');
    for (const other of disks.slice(1)) expect(other.details.join(' ')).not.toContain('Grew most');
  });

  it('rejects a growth record outside the contract', () => {
    const snapshot = hostHealthFixture('growth-measured');
    const bad = {
      ...snapshot,
      signals: { ...snapshot.signals, disk: { ...snapshot.signals.disk, growth: { status: 'guess' } } },
    };
    expect(() => parseHostHealth(bad)).toThrow();
  });
});
