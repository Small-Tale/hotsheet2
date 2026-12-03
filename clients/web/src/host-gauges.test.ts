import { describe, expect, it } from 'vitest';

import type { HostCpuFeedState } from './host-cpu-feed';
import { hostGaugeReadings } from './host-gauges';
import type { HostHealthResourceState } from './host-health-resource';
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
      cpu: { status: 'live', percent: 0, valueText: '0%' },
      memory: { status: 'live', percent: 50, valueText: '50%, 16 GB of 32 GB used' },
      cpuCores: [0],
      cpuTrend: [32, 17],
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
    }
  });

  it('distinguishes expired and missing host samples and preserves host identity', () => {
    const expired = hostGaugeReadings(health(gib, 16 * gib, now), undefined, 'This Computer', now);
    expect(expired).toEqual({
      hostName: 'Studio',
      cpu: { status: 'stale' },
      memory: { status: 'stale' },
      cpuTrend: [],
    });
    const noAmount = hostGaugeReadings(health(2 * gib, gib), undefined, 'Remote host', now);
    expect(noAmount.memory).toEqual({ status: 'unavailable' });
    expect(hostGaugeReadings(undefined, fastCpu(27, 15_000), 'Build server', now)).toEqual({
      hostName: 'Build server',
      cpu: { status: 'stale' },
      memory: { status: 'unavailable' },
      cpuTrend: [],
    });
  });
});
