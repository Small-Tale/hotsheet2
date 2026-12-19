import { describe, expect, it } from 'vitest';

import { type HostHardwareReadings, parseHostHardwareFrame } from './host-hardware-feed';
import {
  BYTE_RATE_TEMPLATE,
  formatByteRate,
  hostHardwareRows,
  OPERATION_RATE_TEMPLATE,
} from './host-hardware-readings';
import { defined } from './test-defined';
import { demoHardwareFrame } from './ux-demo/host-gauge-fixtures';

const now = Date.UTC(2026, 5, 1);

describe('I/O speeds in MB/s and GB/s only (HS2-NEJFE1)', () => {
  it('never uses a kB or TB scale and marks a trickle as under a tenth of a megabyte', () => {
    expect(
      [0, 1, 49_999, 50_000, 100_000, 106_100, 999_999, 3_800_000, 999_000_000, 1e9, 2.45e9, 5e12].map(formatByteRate),
    ).toEqual([
      '0 MB/s',
      '<0.1 MB/s',
      '<0.1 MB/s',
      '0.1 MB/s',
      '0.1 MB/s',
      '0.1 MB/s',
      '1 MB/s',
      '3.8 MB/s',
      '999 MB/s',
      '1 GB/s',
      '2.5 GB/s',
      '5,000 GB/s',
    ]);
  });
});

describe('max-value column templates (HS2-KJH8H0)', () => {
  // Tabular digits draw every digit as wide as 8; a template is the widest shape its column expects.
  const shape = (text: string) => text.replace(/\d/g, '8');
  const fits = (text: string, template: string) => shape(text).length <= template.length;

  it('covers every transfer rate below a thousand megabytes and every gigabyte rate below a hundred', () => {
    expect(BYTE_RATE_TEMPLATE).toBe('888.8 MB/s');
    for (const rate of [0, 1, 49_999, 5e4, 1.23e6, 99.95e6, 123.4e6, 888.8e6, 999.9e6, 1e9, 12.3e9, 99.9e9]) {
      const text = formatByteRate(rate);
      expect(fits(text, BYTE_RATE_TEMPLATE), text).toBe(true);
    }
  });

  it('covers operation rates below a thousand a second, including the trickle floor', () => {
    expect(OPERATION_RATE_TEMPLATE).toBe('888.8 ops/s');
    const frame = demoHardwareFrame(now);
    const readings = frame.readings!;
    const disk = defined(readings.disk.devices[0]);
    for (const ops of [0, 0.05, 1, 42.25, 888.8, 999.9]) {
      const device = { ...disk, rates: { ...disk.rates, read_operations_per_second: ops } };
      const rows = hostHardwareRows(
        { frame: { ...frame, readings: { ...readings, disk: { ...readings.disk, devices: [device] } } } },
        now,
      );
      const text = defined(defined(defined(rows[0]).devices[0]).operations![0]).value;
      expect(fits(text, OPERATION_RATE_TEMPLATE), text).toBe(true);
    }
  });
});

describe('host sidebar hardware', () => {
  it('uses the supplied totals, preserves real zero and keeps VPN traffic in its own row', () => {
    const frame = parseHostHardwareFrame(demoHardwareFrame(now));
    expect(hostHardwareRows({ frame }, now)).toMatchObject([
      {
        kind: 'disk',
        summary: [{ value: '2 MB/s' }, { value: '0 MB/s' }],
        devices: [
          { name: 'External SSD', readings: [{}, {}], operations: [{ value: '42 ops/s' }, { value: '0 ops/s' }] },
        ],
      },
      {
        kind: 'network',
        summary: [{ value: '0.8 MB/s' }, { value: '0.2 MB/s' }],
        devices: [
          { name: 'Wi-Fi (en0)', counted: true },
          { name: 'utun1', readings: [{ value: '0.5 MB/s' }, { value: '<0.1 MB/s' }], counted: false },
        ],
      },
      { kind: 'gpu', summary: [{ value: '0%' }], devices: [{ name: 'GPU 1', readings: [{ value: '0%' }] }] },
      {
        kind: 'memory',
        name: 'Memory bandwidth',
        status: 'ready',
        summary: [{ label: 'Total', value: '15.5 GB/s' }],
        devices: [
          {
            id: 'all_memory_controllers',
            name: 'All memory controllers',
            readings: [
              { label: 'Read', value: '12.4 GB/s' },
              { label: 'Write', value: '3.1 GB/s' },
            ],
          },
        ],
      },
    ]);
  });

  it('leaves unavailable and stale readings empty and never invents a multi-GPU average', () => {
    const frame = demoHardwareFrame(now);
    frame.readings!.gpu.summary_percent = null;
    frame.readings!.gpu.devices.push({ id: 'second', name: 'GPU 2', percent: 60 });
    expect(hostHardwareRows({ frame }, now)[2]).toMatchObject({ status: 'ready', summary: [], devices: [{}, {}] });
    expect(hostHardwareRows({ frame }, now + 15_000).map(({ status }) => status)).toEqual([
      'unavailable',
      'unavailable',
      'unavailable',
      'unavailable',
    ]);
    expect(hostHardwareRows({ frame, error: 'offline' }, now).every(({ devices }) => !devices.length)).toBe(true);
    expect(hostHardwareRows({ frame: { ...frame, status: 'starting', readings: null } }, now)[0]?.status).toBe(
      'warming_up',
    );
    expect(hostHardwareRows({ frame: { ...frame, status: 'unsupported', readings: null } }, now)).toEqual([]);
  });

  it('rejects invalid numbers and omitted fields at the wire boundary', () => {
    const frame = demoHardwareFrame(now);
    expect(() => parseHostHardwareFrame({ ...frame, seq: -1 })).toThrow();
    defined(frame.readings!.gpu.devices[0]).percent = 101;
    expect(() => parseHostHardwareFrame(frame)).toThrow();
    defined(frame.readings!.gpu.devices[0]).percent = null;
    expect(parseHostHardwareFrame(frame)).toEqual(frame);
    frame.readings!.network.aggregate!.receive_bytes_per_second = Number.NaN;
    expect(() => parseHostHardwareFrame(frame)).toThrow();
  });

  it('HS2-Z6M1W2 keeps a measured zero, shows no value when unsupported or unavailable and rejects drift', () => {
    const withBandwidth = (memory_bandwidth: unknown) => {
      const copy = demoHardwareFrame(now);
      copy.readings!.memory_bandwidth = memory_bandwidth as HostHardwareReadings['memory_bandwidth'];
      return copy;
    };
    const none = {
      scope: null,
      read_bytes_per_second: null,
      write_bytes_per_second: null,
      total_bytes_per_second: null,
    };
    const zero = {
      status: 'ready',
      scope: 'all_memory_controllers',
      read_bytes_per_second: 0,
      write_bytes_per_second: 0,
      total_bytes_per_second: 0,
    };
    const memoryRow = (value: unknown) =>
      hostHardwareRows({ frame: parseHostHardwareFrame(withBandwidth(value)) }, now)[3];
    expect(memoryRow(zero)).toMatchObject({ status: 'ready', summary: [{ value: '0 MB/s' }] });
    for (const status of ['unsupported', 'unavailable', 'warming_up'])
      expect(memoryRow({ status, ...none })).toEqual({
        kind: 'memory',
        name: 'Memory bandwidth',
        status,
        summary: [],
        devices: [],
      });
    // A server older than the field sends no memory row.
    const older = demoHardwareFrame(now);
    delete older.readings!.memory_bandwidth;
    expect(hostHardwareRows({ frame: parseHostHardwareFrame(older) }, now).map(({ kind }) => kind)).toEqual([
      'disk',
      'network',
      'gpu',
    ]);
    for (const drifted of [
      { ...zero, scope: null },
      { ...zero, total_bytes_per_second: null },
      { ...zero, read_bytes_per_second: -1 },
      { status: 'unsupported', ...none, scope: 'all_memory_controllers' },
      { status: 'unavailable', ...none, total_bytes_per_second: 0 },
      { status: 'live', ...none },
      null,
    ])
      expect(() => parseHostHardwareFrame(withBandwidth(drifted)), JSON.stringify(drifted)).toThrow();
  });

  it('HS2-5KN88Q carries each GPU memory reading, accepts servers without it and rejects drift', () => {
    const GIB = 1024 ** 3;
    const frame = demoHardwareFrame(now);
    const [first] = frame.readings!.gpu.devices;
    const withVram = (vram: unknown) => {
      const copy = demoHardwareFrame(now);
      copy.readings!.gpu.devices = [{ ...first, vram } as HostHardwareReadings['gpu']['devices'][number]];
      return copy;
    };
    const dedicated = { state: 'dedicated', used_bytes: 3 * GIB, total_bytes: 8 * GIB };
    const shared = { state: 'shared', used_bytes: null, total_bytes: null };
    const unsupported = { state: 'unsupported', used_bytes: null, total_bytes: null };
    for (const vram of [dedicated, shared, unsupported])
      expect(hostHardwareRows({ frame: parseHostHardwareFrame(withVram(vram)) }, now)[2]?.devices[0]).toMatchObject({
        vram,
      });
    expect(hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[2]?.devices[0]).not.toHaveProperty('vram');
    for (const drifted of [
      { ...dedicated, used_bytes: 9 * GIB },
      { ...dedicated, total_bytes: 0 },
      { ...dedicated, used_bytes: null },
      { ...shared, used_bytes: 1 },
      { state: 'external', used_bytes: null, total_bytes: null },
      'shared',
      null,
    ])
      expect(() => parseHostHardwareFrame(withVram(drifted)), JSON.stringify(drifted)).toThrow();
  });

  it('HS2-R2DEM4 carries whether each interface counts toward the total and accepts servers without it', () => {
    const frame = demoHardwareFrame(now);
    const [physical, tunnel] = frame.readings!.network.interfaces;
    expect(hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[1]?.devices).toMatchObject([
      { name: defined(physical).name, counted: true },
      { name: defined(tunnel).name, counted: false },
    ]);
    delete defined(physical).counted;
    delete defined(tunnel).counted;
    const legacy = defined(hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[1]).devices;
    expect(legacy.every((device) => !('counted' in device))).toBe(true);
    expect(() =>
      parseHostHardwareFrame({
        ...frame,
        readings: {
          ...frame.readings!,
          network: {
            ...frame.readings!.network,
            interfaces: [{ ...physical, counted: 'yes' }],
          },
        },
      }),
    ).toThrow();
  });

  it('HS2-R5W6CP carries each interface type, accepts servers without it and rejects unknown types', () => {
    const frame = demoHardwareFrame(now);
    expect(hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[1]?.devices).toMatchObject([
      { name: 'Wi-Fi (en0)', kind: 'wifi' },
      { name: 'utun1', kind: 'vpn' },
    ]);
    const [physical] = frame.readings!.network.interfaces;
    const withInterface = (item: unknown) => ({
      ...frame,
      readings: { ...frame.readings!, network: { ...frame.readings!.network, interfaces: [item] } },
    });
    for (const kind of ['ethernet', 'wifi', 'cellular', 'vpn', 'virtual', 'other'])
      expect(() => parseHostHardwareFrame(withInterface({ ...physical, kind }))).not.toThrow();
    const legacy = { ...physical };
    delete legacy.kind;
    expect(
      hostHardwareRows({ frame: parseHostHardwareFrame(withInterface(legacy)) }, now)[1]?.devices[0],
    ).not.toHaveProperty('kind');
    expect(() => parseHostHardwareFrame(withInterface({ ...physical, kind: 'satellite' }))).toThrow();
  });
});
