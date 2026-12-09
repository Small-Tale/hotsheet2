import { describe, expect, it } from 'vitest';

import type { HostCpuCoreKind, HostCpuFeedState } from './host-cpu-feed';
import { hostGaugeReadings } from './host-gauges';
import type { HostHardwareFrame } from './host-hardware-feed';
import type { HostHealthResourceState } from './host-health-resource';
import { demoHardwareFrame } from './ux-demo/host-gauge-fixtures';
import { hostHealthFixture } from './ux-demo/host-health-fixtures';

const now = Date.UTC(2026, 11, 1);
const gib = 1024 ** 3;

function health(available: number | null, total: number | null, deadline = now + 60_000): HostHealthResourceState {
  const snapshot = hostHealthFixture('normal');
  return {
    loading: false,
    snapshot: {
      ...snapshot,
      host: { ...snapshot.host, name: 'Studio' },
      sampled_at: new Date(now - 10_000).toISOString(),
      valid_until_ms: deadline,
      signals: {
        ...snapshot.signals,
        memory: { ...snapshot.signals.memory, available_bytes: available, total_bytes: total },
        cpu: {
          ...snapshot.signals.cpu,
          busy_percent: 12,
          history: {
            bucket_seconds: 300,
            ends_at: new Date(now).toISOString(),
            average_percent: [14, null, 32, 17],
          },
        },
      },
    },
  };
}

function fastCpu(percent: number, ago: number): Required<Pick<HostCpuFeedState, 'frame'>> {
  return {
    frame: {
      seq: 7,
      status: 'live',
      busy_percent: percent,
      sampled_at: new Date(now - ago).toISOString(),
      core_percent: [percent],
      interval_ms: 2_000,
    },
  };
}

describe('sidebar host gauges (HS2-EQFKM2)', () => {
  it('prefers fast CPU, uses physical memory and preserves recent history after a gap', () => {
    expect(hostGaugeReadings(health(16 * gib, 32 * gib), fastCpu(0, 2_000), 'Remote host', now)).toEqual({
      hostName: 'Studio',
      hasReport: true,
      nowMs: now - 2_000,
      cpu: { status: 'live', percent: 0, valueText: '0%' },
      memory: { status: 'live', percent: 50, valueText: '50%, 16 GB of 32 GB used' },
      memoryTotalBytes: 32 * gib,
      cpuCores: [0],
      cpuCoreCount: 1,
      cpuTrend: [32, 17],
      report: { ageMs: 2_000, current: true },
    });
    expect(hostGaugeReadings(health(0, gib), undefined, 'Remote host', now).memory).toMatchObject({
      status: 'live',
      percent: 100,
    });
    expect(hostGaugeReadings(health(gib, gib), undefined, 'Remote host', now).memory).toMatchObject({
      status: 'live',
      percent: 0,
    });
  });

  it('uses a fresh sampled CPU instead of a stale or failed fast reading', () => {
    const sampled = health(gib, 16 * gib);
    expect(hostGaugeReadings(sampled, fastCpu(60, 15_000), 'This Computer', now).cpu).toMatchObject({ percent: 12 });
    expect(
      hostGaugeReadings(sampled, { ...fastCpu(99, 1_000), error: 'offline' }, 'This Computer', now).cpu,
    ).toMatchObject({ percent: 12 });
  });

  it('HS2-H6CKF2 keeps ordered core values only while the whole frame is usable', () => {
    const sampled = health(gib, 16 * gib);
    const frame = { ...fastCpu(40, 2_000).frame, core_percent: [0, 100, 19.5] };
    expect(hostGaugeReadings(sampled, { frame }, 'Build server', now)).toMatchObject({
      cpu: { status: 'live', percent: 40 },
      cpuCores: [0, 100, 19.5],
      cpuTrend: [32, 17],
    });
    for (const feed of [
      { frame: { ...frame, core_percent: [] } },
      { frame: { ...frame, core_percent: [10, Number.NaN] } },
      { frame: { ...frame, status: 'unsupported' as const } },
      { frame: { ...frame, status: 'unavailable' as const } },
      { frame, error: 'offline' },
      fastCpu(40, 15_000),
    ]) {
      const readings = hostGaugeReadings(sampled, feed, 'Build server', now);
      expect(readings.cpuTrend).toEqual([32, 17]);
      expect(readings.cpuCores).toBeUndefined();
      // The core count is the frame's own; a stale, failed or partly unreadable frame still has it (HS2-D2TY03).
      expect(readings.cpuCoreCount).toBe(feed.frame.core_percent.length || undefined);
    }
  });

  it('HS2-MS8V19 carries core kinds only beside the cores they describe', () => {
    const sampled = health(gib, 16 * gib);
    const frame = {
      ...fastCpu(40, 2_000).frame,
      core_percent: [5, 90],
      core_kind: ['efficiency' as const, 'performance' as const],
    };
    expect(hostGaugeReadings(sampled, { frame }, 'Studio', now)).toMatchObject({
      cpuCores: [5, 90],
      cpuCoreKinds: ['efficiency', 'performance'],
    });
    for (const feed of [
      { frame: { ...frame, core_kind: ['performance' as const] } },
      { frame: { ...frame, core_kind: ['unknown' as const, 'unknown' as const] } },
      { frame: { ...frame, core_kind: undefined } },
    ])
      expect(hostGaugeReadings(sampled, feed, 'Studio', now).cpuCoreKinds).toBeUndefined();
    // Kinds never outlive the cores: a stale frame drops both.
    expect(hostGaugeReadings(sampled, { frame, error: 'offline' }, 'Studio', now).cpuCoreKinds).toBeUndefined();
    // HS2-DZT1E2: the OS's tier names travel only beside the kinds they name.
    const names = { performance: 'Super', efficiency: 'Efficiency' };
    expect(hostGaugeReadings(sampled, { frame: { ...frame, core_kind_names: names } }, 'Studio', now)).toMatchObject({
      cpuCoreKinds: ['efficiency', 'performance'],
      cpuCoreKindNames: names,
    });
    expect(hostGaugeReadings(sampled, { frame }, 'Studio', now).cpuCoreKindNames).toBeUndefined();
    for (const unnamed of [
      { ...frame, core_kind: ['performance' as const], core_kind_names: names },
      { ...frame, core_kind_names: { performance: ' ' } },
      { ...frame, core_kind_names: {} },
    ])
      expect(hostGaugeReadings(sampled, { frame: unnamed }, 'Studio', now).cpuCoreKindNames).toBeUndefined();
  });

  it('distinguishes expired and missing host samples and preserves host identity', () => {
    const expired = hostGaugeReadings(health(gib, 16 * gib, now), undefined, 'This Computer', now);
    expect(expired).toEqual({
      hostName: 'Studio',
      hasReport: true,
      cpu: { status: 'stale' },
      memory: { status: 'stale' },
      // A stale sample still states the host's physical memory, which does not change (HS2-NX41K9).
      memoryTotalBytes: 16 * gib,
      cpuTrend: [],
      report: { ageMs: 10_000, current: false },
    });
    const noAmount = hostGaugeReadings(health(2 * gib, gib), undefined, 'Remote host', now);
    expect(noAmount.memory).toEqual({ status: 'unavailable' });
    expect(hostGaugeReadings(health(gib, 0), undefined, 'Remote host', now).memoryTotalBytes).toBeUndefined();
    expect(hostGaugeReadings(undefined, undefined, 'Remote host', now).memoryTotalBytes).toBeUndefined();
    expect(hostGaugeReadings(undefined, fastCpu(27, 15_000), 'Build server', now)).toEqual({
      hostName: 'Build server',
      hasReport: true,
      cpu: { status: 'stale' },
      memory: { status: 'unavailable' },
      cpuCoreCount: 1,
      cpuTrend: [],
      report: { ageMs: 15_000, current: false },
    });
  });

  it('HS2-34KY0D reports the age and freshness of the newest sample through initial, fresh, stale and offline', () => {
    // Initial: nothing reported, so no freshness claim at all.
    expect(hostGaugeReadings(undefined, undefined, 'This Computer', now).report).toBeUndefined();
    // Fresh: the newest of the fast frame and the snapshot sets the age.
    expect(hostGaugeReadings(health(gib, 16 * gib), fastCpu(5, 2_000), 'This Computer', now).report).toEqual({
      ageMs: 2_000,
      current: true,
    });
    expect(hostGaugeReadings(health(gib, 16 * gib), undefined, 'This Computer', now + 120_000).report).toEqual({
      ageMs: 130_000,
      current: false,
    });
    // Stale: a fast frame past its cutoff no longer counts as current, though it is the newest sample.
    expect(hostGaugeReadings(health(gib, 16 * gib, now - 1), fastCpu(5, 20_000), 'This Computer', now).report).toEqual({
      ageMs: 10_000,
      current: false,
    });
    // Offline: a failing feed is not current even while its last sample is young.
    expect(
      hostGaugeReadings(
        { ...health(gib, 16 * gib), error: 'offline' },
        { ...fastCpu(5, 1_000), error: 'offline' },
        'This Computer',
        now,
      ).report,
    ).toEqual({ ageMs: 1_000, current: false });
    // A feed answering without a sample time makes no claim; a failing one is not updating.
    expect(
      hostGaugeReadings(undefined, { frame: { seq: 1, status: 'unavailable' } as never }, 'This Computer', now).report,
    ).toBeUndefined();
    expect(hostGaugeReadings(undefined, { error: 'offline' }, 'This Computer', now).report).toEqual({
      current: false,
    });
    // A fresh hardware sample alone is current; once it is past its cutoff it is not.
    const hardwareAt = (ago: number) =>
      ({
        frame: {
          seq: 3,
          status: 'live',
          sampled_at: new Date(now - ago).toISOString(),
          interval_ms: 2_000,
          readings: null,
        },
      }) as never;
    expect(hostGaugeReadings(undefined, undefined, 'This Computer', now, hardwareAt(4_000)).report).toEqual({
      ageMs: 4_000,
      current: true,
    });
    expect(hostGaugeReadings(undefined, undefined, 'This Computer', now, hardwareAt(16_000)).report).toEqual({
      ageMs: 16_000,
      current: false,
    });
  });

  it('HS2-A7E4H1 marks the per-core meter pending only while a selected feed awaits its first live frame', () => {
    const sampled = health(gib, 16 * gib);
    const live = {
      ...fastCpu(40, 2_000).frame,
      core_percent: [5, 90],
      core_kind: ['efficiency', 'performance'] as HostCpuCoreKind[],
    };
    const starting = { ...live, status: 'starting' as const, sampled_at: null, busy_percent: null };
    const remembered = { count: 8 };
    const at = (feed: HostCpuFeedState | undefined, memory?: { count?: number }) =>
      hostGaugeReadings(sampled, feed, 'Studio', now, undefined, memory).cpuCoresPending;
    // Selected, nothing answered yet: pending, with this host's remembered layout when there is one.
    expect(at({})).toEqual({});
    expect(at({}, remembered)).toEqual(remembered);
    // A starting frame already names its cores; its own layout wins over memory.
    expect(at({ frame: starting }, remembered)).toEqual({ count: 2, kinds: ['efficiency', 'performance'] });
    // HS2-DZT1E2: the layout carries the OS's tier names too.
    expect(at({ frame: { ...starting, core_kind_names: { performance: 'Super' } } })).toEqual({
      count: 2,
      kinds: ['efficiency', 'performance'],
      kindNames: { performance: 'Super' },
    });
    expect(at({ frame: { ...starting, core_percent: [] } }, remembered)).toEqual(remembered);
    // Live cores, an unsupported, unavailable or failed feed, a stale frame, or no selected feed: never pending.
    for (const feed of [
      { frame: live },
      { frame: { ...live, status: 'unsupported' as const } },
      { frame: { ...live, status: 'unavailable' as const } },
      { error: 'offline' },
      { frame: starting, error: 'offline' },
      fastCpu(40, 15_000),
      undefined,
    ])
      expect(at(feed, remembered), JSON.stringify(feed)).toBeUndefined();
    expect(hostGaugeReadings(sampled, { frame: live }, 'Studio', now).cpuCores).toEqual([5, 90]);
  });

  it('HS2-4F4EBG distinguishes first-host reports from absent endpoints and sampler startup', () => {
    const unsupported: HostHardwareFrame = {
      seq: 0,
      status: 'unsupported',
      sampled_at: null,
      interval_ms: 0,
      readings: null,
    };
    const starting = { ...fastCpu(42, 0).frame, status: 'starting' as const, sampled_at: null, busy_percent: null };
    const host = (
      healthState: HostHealthResourceState | undefined,
      cpu: HostCpuFeedState | undefined,
      hardware?: HostHardwareFrame,
    ) => hostGaugeReadings(healthState, cpu, 'Build server', now, hardware ? { frame: hardware } : undefined);

    expect(host(undefined, undefined).hasReport).toBe(false);
    expect(host({ loading: false, error: '404' }, { error: '404' }, unsupported)).toMatchObject({
      hasReport: false,
      cpu: { status: 'unavailable' },
      memory: { status: 'unavailable' },
    });
    expect(host(undefined, { frame: starting }, { ...unsupported, status: 'starting' }).hasReport).toBe(false);
    expect(host({ ...health(null, null, now), error: 'offline' }, undefined).hasReport).toBe(true);
    expect(host(undefined, { ...fastCpu(42, 15_000), error: 'offline' }).hasReport).toBe(true);
    expect(host(undefined, { frame: { ...starting, status: 'unavailable' } }).hasReport).toBe(true);
    expect(host(undefined, undefined, demoHardwareFrame(now)).hasReport).toBe(true);
    expect(host(undefined, undefined, { ...unsupported, status: 'unavailable' }).hasReport).toBe(true);
    expect(host(undefined, undefined, unsupported).hasReport).toBe(false);
  });
  it('HS2-RV6YTR ticks the AI graph on the newest live frame, never on the render clock', () => {
    const at = (
      renderMs: number,
      cpu?: Parameters<typeof hostGaugeReadings>[1],
      hardware?: Parameters<typeof hostGaugeReadings>[4],
    ) => hostGaugeReadings(undefined, cpu, 'This Computer', renderMs, hardware).nowMs;
    // Two renders between frames see the same tick: an unrelated render changes nothing.
    expect(at(now, fastCpu(10, 2_000))).toBe(now - 2_000);
    expect(at(now + 700, fastCpu(10, 2_000))).toBe(now - 2_000);
    // The newer of a current CPU and hardware frame wins.
    const hardware = (ago: number) =>
      ({
        frame: {
          seq: 4,
          status: 'live',
          sampled_at: new Date(now - ago).toISOString(),
          interval_ms: 2_000,
          readings: null,
        },
      }) as never;
    expect(at(now, fastCpu(10, 3_000), hardware(1_000))).toBe(now - 1_000);
    // A stale or missing feed makes no tick, so the graph falls back to whole minutes.
    expect(at(now, fastCpu(10, 15_000))).toBeUndefined();
    expect(at(now)).toBeUndefined();
    expect(at(now, { error: 'offline' })).toBeUndefined();
  });
});
