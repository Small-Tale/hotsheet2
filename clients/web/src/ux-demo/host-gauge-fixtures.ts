import type { HostGaugeReadings } from '../host-gauges';
import type { HostHardwareFrame } from '../host-hardware-feed';
import { hostHardwareRows } from '../host-hardware-readings';

export function demoHardwareFrame(now: number): HostHardwareFrame {
  const diskRates = {
    read_bytes_per_second: 2_000_000,
    write_bytes_per_second: 0,
    read_operations_per_second: 42,
    write_operations_per_second: 0,
  };
  const linkRates = { receive_bytes_per_second: 820_000, transmit_bytes_per_second: 240_000 };
  return {
    seq: 1,
    status: 'live',
    sampled_at: new Date(now).toISOString(),
    interval_ms: 2_000,
    readings: {
      disk: {
        status: 'ready',
        aggregate: diskRates,
        devices: [{ id: 'disk-external', name: 'External SSD', rates: diskRates }],
      },
      network: {
        status: 'ready',
        aggregate: linkRates,
        interfaces: [
          { id: 'network-wifi', name: 'Wi-Fi (en0)', rates: linkRates, counted: true, kind: 'wifi' },
          {
            id: 'network-tunnel',
            name: 'utun1',
            rates: { receive_bytes_per_second: 510_000, transmit_bytes_per_second: 20_000 },
            // A tunnel's traffic also crosses the physical interface, so the total leaves it out (HS2-R2DEM4).
            counted: false,
            kind: 'vpn',
          },
        ],
      },
      gpu: { status: 'ready', summary_percent: 0, devices: [{ id: 'gpu', name: 'GPU 1', percent: 0 }] },
      // HS2-Z6M1W2: measured memory-controller traffic, the total and its read/write split.
      memory_bandwidth: {
        status: 'ready',
        scope: 'all_memory_controllers',
        read_bytes_per_second: 12_400_000_000,
        write_bytes_per_second: 3_100_000_000,
        total_bytes_per_second: 15_500_000_000,
      },
    },
  };
}

/** HS2-Z6M1W2: a host with no verified memory-bandwidth reader (Linux, Windows, Intel Macs). */
export function demoHardwareFrameWithoutMemoryBandwidth(now: number): HostHardwareFrame {
  const frame = demoHardwareFrame(now);
  frame.readings!.memory_bandwidth = {
    status: 'unsupported',
    scope: null,
    read_bytes_per_second: null,
    write_bytes_per_second: null,
    total_bytes_per_second: null,
  };
  return frame;
}

const sampleTime = Date.UTC(2026, 0, 1);
const gib = 1024 ** 3;

export const hostGaugeDemoReadings: HostGaugeReadings = {
  hostName: 'Studio',
  hasReport: true,
  cpu: { status: 'live', percent: 42, valueText: '42%' },
  memory: { status: 'live', percent: 66, valueText: '66%, 21 GB of 32 GB used' },
  memoryTotalBytes: 32 * gib,
  cpuTrend: [24, 32, 17, 54, 42],
  report: { ageMs: 2_000, current: true },
  hardware: hostHardwareRows({ frame: demoHardwareFrame(sampleTime) }, sampleTime),
  disks: [
    {
      id: 'disk-external',
      label: 'External SSD',
      mount: '/synthetic/volumes/external-ssd',
      store: false,
      manual: false,
      decision: 'included',
      present: true,
      status: 'normal',
      reason: null,
      free_bytes: 900 * gib,
      total_bytes: 1863 * gib,
      consumption_bytes_per_hour: 0,
      hours_to_full: null,
    },
  ],
};

export const unsupportedMemoryBandwidthDemoReadings: HostGaugeReadings = {
  ...hostGaugeDemoReadings,
  hardware: hostHardwareRows({ frame: demoHardwareFrameWithoutMemoryBandwidth(sampleTime) }, sampleTime),
};

export const remoteHostGaugeDemoReadings: HostGaugeReadings = {
  hostName: 'Remote build machine',
  hasReport: true,
  cpu: { status: 'stale' },
  memory: { status: 'unavailable' },
  cpuTrend: [],
  // Its CPU sample is past the freshness cutoff, so the header must not claim it is current (HS2-34KY0D).
  report: { ageMs: 12 * 60_000, current: false },
};
