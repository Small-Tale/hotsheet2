import type {
  HostDiskRates,
  HostGpuVram,
  HostHardwareFeedState,
  HostMemoryBandwidth,
  HostNetworkKind,
  HostNetworkRates,
} from './host-hardware-feed';

type Availability = 'ready' | 'unsupported' | 'unavailable' | 'warming_up';
/**
 * Words for a reading that is not ready. A ready row shows its readings, so it has no label; the retired
 * sidebar host readout's "No host total" fallback read as an error (HS2-X4CCDQ).
 */
export const HOST_HARDWARE_STATUS_LABELS = {
  unsupported: 'Unsupported',
  unavailable: 'Unavailable',
  warming_up: 'Warming up',
} satisfies Record<Exclude<Availability, 'ready'>, string>;

export type HostHardwareReading = { label: string; value: string; raw: number };

export interface HostHardwareRow {
  kind: 'disk' | 'network' | 'gpu' | 'memory';
  name: string;
  status: Availability;
  summary: HostHardwareReading[];
  devices: {
    id: string;
    name: string;
    readings: HostHardwareReading[];
    operations?: HostHardwareReading[];
    /** HS2-R2DEM4: false when the row's traffic stays out of the summary total. */
    counted?: boolean;
    /** HS2-R5W6CP: a network interface's best-guess type, when the server reports one. */
    kind?: HostNetworkKind;
    /** HS2-5KN88Q: a GPU's dedicated VRAM, or that it shares system memory, when the server reports it. */
    vram?: HostGpuVram;
  }[];
}

const MAX_AGE = 15_000;
const decimal = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });

/**
 * An I/O speed in MB/s or GB/s only (HS2-NEJFE1): 0.1 MB/s reads better than 100 kB/s, so nothing
 * smaller than a tenth of a megabyte gets its own scale; a nonzero trickle shows as under 0.1 MB/s (`<0.1 MB/s`).
 */
export function formatByteRate(rate: number): string {
  if (rate >= 1e9) return `${decimal.format(rate / 1e9)} GB/s`;
  if (rate > 0 && rate < 5e4) return '<0.1 MB/s';
  return `${decimal.format(rate / 1e6)} MB/s`;
}

const bytesPerSecond = formatByteRate;

/**
 * HS2-KJH8H0: the widest transfer and operation rates a reading column is expected to show, the reviewer's
 * `888.8 MB/s` and `888.8 ops/s`. Each numeric column is at least this wide, so it holds still as values change.
 */
export const BYTE_RATE_TEMPLATE = '888.8 MB/s';
export const OPERATION_RATE_TEMPLATE = '888.8 ops/s';

function reading(label: string, value: number | null, format: (value: number) => string): HostHardwareReading[] {
  return value === null ? [] : [{ label, value: format(value), raw: value }];
}

function diskRates(rates: HostDiskRates | null): HostHardwareReading[] {
  if (!rates) return [];
  return [
    ...reading('Read', rates.read_bytes_per_second, bytesPerSecond),
    ...reading('Write', rates.write_bytes_per_second, bytesPerSecond),
  ];
}

function diskOperations(rates: HostDiskRates): HostHardwareReading[] {
  const operationRate = (rate: number) => `${rate > 0 && rate < 0.1 ? '<0.1' : decimal.format(rate)} ops/s`;
  return [
    ...reading('Read', rates.read_operations_per_second, operationRate),
    ...reading('Write', rates.write_operations_per_second, operationRate),
  ];
}

function networkRates(rates: HostNetworkRates | null): HostHardwareReading[] {
  if (!rates) return [];
  return [
    ...reading('RX', rates.receive_bytes_per_second, bytesPerSecond),
    ...reading('TX', rates.transmit_bytes_per_second, bytesPerSecond),
  ];
}

function gpuReading(percent: number | null): HostHardwareReading[] {
  return reading('Activity', percent, (value) => `${value}%`);
}

const MEMORY_BANDWIDTH = 'Memory bandwidth';

/**
 * HS2-Z6M1W2: the measured total is the summary (the compact line); the expanded row keeps it and names the
 * counters' scope with the read/write split beneath. No per-requester (CPU/GPU/media) split is published.
 */
function memoryRow(memory: HostMemoryBandwidth): HostHardwareRow {
  const row: HostHardwareRow = {
    kind: 'memory',
    name: MEMORY_BANDWIDTH,
    status: memory.status,
    summary: [],
    devices: [],
  };
  if (memory.status !== 'ready') return row;
  return {
    ...row,
    summary: reading('Total', memory.total_bytes_per_second, bytesPerSecond),
    devices: [
      {
        id: memory.scope,
        name: 'All memory controllers',
        readings: [
          ...reading('Read', memory.read_bytes_per_second, bytesPerSecond),
          ...reading('Write', memory.write_bytes_per_second, bytesPerSecond),
        ],
      },
    ],
  };
}

export function hostHardwareRows(feed: HostHardwareFeedState | undefined, nowMs: number): HostHardwareRow[] {
  const names = { disk: 'Disk I/O', network: 'Network I/O', gpu: 'GPU', memory: MEMORY_BANDWIDTH } as const;
  const frame = feed?.frame;
  if (!feed || (!frame && !feed.error) || (frame?.status === 'unsupported' && !frame.readings)) return [];
  const sampleAge = nowMs - Date.parse(frame?.sampled_at ?? '');
  const usable = frame?.status === 'unsupported' || (Number.isFinite(sampleAge) && sampleAge < MAX_AGE);
  const metrics = usable && !feed.error ? frame?.readings : undefined;
  if (!metrics) {
    const status = !feed.error && frame?.status === 'starting' ? 'warming_up' : 'unavailable';
    return (['disk', 'network', 'gpu', 'memory'] as const).map((kind) => ({
      kind,
      name: names[kind],
      status,
      summary: [],
      devices: [],
    }));
  }
  return [
    {
      kind: 'disk',
      name: names.disk,
      status: metrics.disk.status,
      summary: diskRates(metrics.disk.aggregate),
      devices: metrics.disk.devices.map(({ id, name, rates }) => ({
        id,
        name,
        readings: diskRates(rates),
        operations: diskOperations(rates),
      })),
    },
    {
      kind: 'network',
      name: names.network,
      status: metrics.network.status,
      summary: networkRates(metrics.network.aggregate),
      devices: metrics.network.interfaces.map(({ id, name, rates, counted, kind }) => ({
        id,
        name,
        readings: networkRates(rates),
        ...(counted === undefined ? {} : { counted }),
        ...(kind === undefined ? {} : { kind }),
      })),
    },
    {
      kind: 'gpu',
      name: names.gpu,
      status: metrics.gpu.status,
      summary: gpuReading(metrics.gpu.summary_percent),
      devices: metrics.gpu.devices.map(({ id, name, percent, vram }) => ({
        id,
        name,
        readings: gpuReading(percent),
        ...(vram === undefined ? {} : { vram }),
      })),
    },
    ...(metrics.memory_bandwidth ? [memoryRow(metrics.memory_bandwidth)] : []),
  ];
}
