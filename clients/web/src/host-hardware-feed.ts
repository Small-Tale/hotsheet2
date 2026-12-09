import type { HostCpuStatus, HostPollFeedState } from './host-cpu-feed';
import { type ResponseParser, ServerResponseShapeError } from './server-response-parsers';

type Availability = 'unsupported' | 'unavailable' | 'warming_up' | 'ready';

export interface HostDiskRates {
  read_bytes_per_second: number | null;
  write_bytes_per_second: number | null;
  read_operations_per_second: number | null;
  write_operations_per_second: number | null;
}

export interface HostNetworkRates {
  receive_bytes_per_second: number | null;
  transmit_bytes_per_second: number | null;
}

interface NamedReading {
  id: string;
  name: string;
}

/** HS2-R2DEM4: whether the row is part of its frame's total; absent from servers older than the field. */
interface CountedReading {
  counted?: boolean;
}

/** HS2-R5W6CP: the server's best guess at a network interface's type. */
export type HostNetworkKind = 'ethernet' | 'wifi' | 'cellular' | 'vpn' | 'virtual' | 'other';
const NETWORK_KINDS = new Set<unknown>(['ethernet', 'wifi', 'cellular', 'vpn', 'virtual', 'other']);

export interface HostHardwareReadings {
  disk: {
    status: Availability;
    aggregate: HostDiskRates | null;
    devices: (NamedReading & CountedReading & { rates: HostDiskRates })[];
  };
  network: {
    status: Availability;
    aggregate: HostNetworkRates | null;
    interfaces: (NamedReading & CountedReading & { rates: HostNetworkRates; kind?: HostNetworkKind })[];
  };
  gpu: {
    status: Exclude<Availability, 'warming_up'>;
    summary_percent: number | null;
    devices: (NamedReading & { percent: number | null; vram?: HostGpuVram })[];
  };
  /** HS2-Z6M1W2: measured host DRAM traffic; absent from servers older than the field. */
  memory_bandwidth?: HostMemoryBandwidth;
}

/**
 * HS2-Z6M1W2: measured memory-controller traffic. `ready` carries all three rates and the counters' scope;
 * every other status carries none, so an unsupported or unavailable reader never reads as zero.
 */
export type HostMemoryBandwidth =
  | {
      status: 'ready';
      scope: 'all_memory_controllers';
      read_bytes_per_second: number;
      write_bytes_per_second: number;
      total_bytes_per_second: number;
    }
  | {
      status: 'unsupported' | 'unavailable' | 'warming_up';
      scope: null;
      read_bytes_per_second: null;
      write_bytes_per_second: null;
      total_bytes_per_second: null;
    };

export interface HostHardwareFrame {
  seq: number;
  status: HostCpuStatus;
  sampled_at: string | null;
  interval_ms: number;
  readings: HostHardwareReadings | null;
}

const STATUSES = new Set(['unsupported', 'starting', 'live', 'unavailable']);
const AVAILABILITY = new Set(['unsupported', 'unavailable', 'warming_up', 'ready']);
const GPU_AVAILABILITY = new Set(['unsupported', 'unavailable', 'ready']);

/**
 * HS2-5KN88Q: a GPU's memory. `dedicated` carries used and total bytes; `shared` means the GPU uses system
 * memory; `unsupported` means the driver reports neither. Absent from servers older than the field.
 */
export type HostGpuVram =
  | { state: 'dedicated'; used_bytes: number; total_bytes: number }
  | { state: 'shared' | 'unsupported'; used_bytes: null; total_bytes: null };

function gpuVram(value: unknown) {
  if (value === undefined) return true;
  if (!record(value)) return false;
  if (value.state === 'dedicated')
    return (
      number(value.used_bytes) &&
      number(value.total_bytes) &&
      value.total_bytes > 0 &&
      value.used_bytes <= value.total_bytes
    );
  return (
    (value.state === 'shared' || value.state === 'unsupported') &&
    value.used_bytes === null &&
    value.total_bytes === null
  );
}
const MEMORY_BANDWIDTH_RATES = ['read_bytes_per_second', 'write_bytes_per_second', 'total_bytes_per_second'];

function memoryBandwidth(value: unknown) {
  if (value === undefined) return true;
  if (!record(value) || typeof value.status !== 'string' || !AVAILABILITY.has(value.status)) return false;
  if (value.status === 'ready')
    return value.scope === 'all_memory_controllers' && MEMORY_BANDWIDTH_RATES.every((key) => number(value[key]));
  return value.scope === null && MEMORY_BANDWIDTH_RATES.every((key) => value[key] === null);
}

const DISK_RATES = [
  'read_bytes_per_second',
  'write_bytes_per_second',
  'read_operations_per_second',
  'write_operations_per_second',
];
const NETWORK_RATES = ['receive_bytes_per_second', 'transmit_bytes_per_second'];

const record = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value);
const number = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value) && value >= 0;
const nullablePercent = (value: unknown) => value === null || (number(value) && value <= 100);
const named = (value: unknown): value is Record<string, unknown> & NamedReading =>
  record(value) && typeof value.id === 'string' && typeof value.name === 'string';
const rates = (value: unknown, fields: readonly string[]) =>
  record(value) && fields.every((key) => value[key] === null || number(value[key]));

function io(value: unknown, rowsField: string, rateFields: readonly string[]) {
  return (
    record(value) &&
    typeof value.status === 'string' &&
    AVAILABILITY.has(value.status) &&
    (value.aggregate === null || rates(value.aggregate, rateFields)) &&
    Array.isArray(value[rowsField]) &&
    value[rowsField].every(
      (item) =>
        named(item) &&
        rates(item.rates, rateFields) &&
        (item.counted === undefined || typeof item.counted === 'boolean') &&
        (item.kind === undefined || NETWORK_KINDS.has(item.kind)),
    )
  );
}

function hardware(value: unknown) {
  if (!record(value) || !io(value.disk, 'devices', DISK_RATES) || !io(value.network, 'interfaces', NETWORK_RATES))
    return false;
  const gpu = value.gpu;
  return (
    record(gpu) &&
    typeof gpu.status === 'string' &&
    GPU_AVAILABILITY.has(gpu.status) &&
    nullablePercent(gpu.summary_percent) &&
    Array.isArray(gpu.devices) &&
    gpu.devices.every((item) => named(item) && nullablePercent(item.percent) && gpuVram(item.vram)) &&
    memoryBandwidth(value.memory_bandwidth)
  );
}

export const parseHostHardwareFrame: ResponseParser<HostHardwareFrame> = (value) => {
  if (
    !record(value) ||
    !number(value.seq) ||
    !Number.isSafeInteger(value.seq) ||
    typeof value.status !== 'string' ||
    !STATUSES.has(value.status) ||
    (value.sampled_at !== null && typeof value.sampled_at !== 'string') ||
    !number(value.interval_ms) ||
    (value.readings !== null && !hardware(value.readings))
  )
    throw new ServerResponseShapeError('live hardware');
  return value as unknown as HostHardwareFrame;
};

export type HostHardwareFeedState = HostPollFeedState<HostHardwareFrame>;
