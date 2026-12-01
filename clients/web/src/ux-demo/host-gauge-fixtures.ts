import type { HostGaugeReadings } from '../host-gauges';

export const hostGaugeDemoReadings: HostGaugeReadings = {
  hostName: 'Studio',
  cpu: { status: 'live', percent: 42, valueText: '42%' },
  memory: { status: 'live', percent: 66, valueText: '66%, 21 GB of 32 GB used' },
  cpuTrend: [24, 32, 17, 54, 42],
};

export const remoteHostGaugeDemoReadings: HostGaugeReadings = {
  hostName: 'Remote build machine',
  cpu: { status: 'stale' },
  memory: { status: 'unavailable' },
  cpuTrend: [],
};
